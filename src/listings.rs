//! One explicit search fetches at most one page of ten listings.
use crate::scout::{RateCache, Rates};
use chrono::{DateTime, Utc};
use eframe::egui;
use regex::Regex;
use reqwest::{
    Url,
    blocking::{Client, Response},
    header::HeaderMap,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const API: &str = "https://www.pathofexile.com/api/trade2/";
const SEARCH_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
struct Matches {
    id: String,
    result: Vec<String>,
    total: usize,
}

#[derive(Deserialize)]
struct Page {
    result: Vec<Option<Hit>>,
}
#[derive(Deserialize)]
struct Hit {
    id: String,
    listing: Listing,
    #[serde(default)]
    item: Value,
}
#[derive(Deserialize)]
struct Listing {
    price: Option<Price>,
    indexed: Option<String>,
    account: Option<Account>,
}

#[derive(Deserialize)]
struct Account {
    name: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Price {
    pub amount: f64,
    pub currency: String,
    #[serde(skip)]
    pub exalted: Option<f64>,
    #[serde(skip)]
    pub indexed: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub account: Option<String>,
    #[serde(skip)]
    pub level: Option<u64>,
    #[serde(skip)]
    pub quality: Option<i16>,
    #[serde(skip)]
    pub dps: Option<f64>,
    #[serde(skip)]
    pub corrupted: bool,
    #[serde(skip)]
    pub description: String,
}

// Trade uses both plain text and inline links like [Evasion|Evasion Rating].
fn description(item: &Value) -> String {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[(?:[^\[\]|]*\|)?([^\[\]]+)\]").unwrap());
    let mut lines = String::new();
    for field in ["name", "baseType"] {
        if let Some(text) = item[field].as_str().filter(|s| !s.is_empty()) {
            lines.push_str(text);
            lines.push('\n');
        }
    }
    for key in [
        "implicitMods",
        "runeMods",
        "explicitMods",
        "craftedMods",
        "fracturedMods",
    ] {
        if let Some(mods) = item[key].as_array() {
            for m in mods {
                if let Some(text) = m.as_str().or_else(|| m["description"].as_str()) {
                    lines.push_str(text);
                    // Trade also returns fractured rolls inside explicitMods.
                    if key == "fracturedMods"
                        || m["domain"] == "fractured"
                        || m["flags"]["fractured"] == true
                    {
                        lines.push_str(" (Fractured)");
                    }
                    lines.push('\n');
                }
            }
        }
    }
    LINK.replace_all(lines.trim_end(), "$1").into_owned()
}

fn quality(item: &Value) -> Option<i16> {
    let props = item["properties"].as_array()?;
    let quality = props
        .iter()
        .find(|p| p["type"] == 6 || matches!(p["name"].as_str(), Some("Quality" | "[Quality]")));
    if let Some(prop) = quality {
        return prop["values"][0][0]
            .as_str()?
            .trim_end_matches('%')
            .parse()
            .ok();
    }
    // At 0% Trade omits Quality on cut gems and equipment.
    if item["frameType"] == 4 && props.iter().any(|p| p["type"] == 5) {
        return Some(0);
    }
    props
        .iter()
        .any(|p| {
            matches!(p["type"].as_u64(), Some(9..=18))
                || (p["type"] == 109
                    && !matches!(p["name"].as_str(), Some("Quiver" | "Belt" | "Jewel")))
        })
        .then_some(0)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Cheapest,
    Newest,
}

impl Sort {
    fn trade(self) -> Value {
        match self {
            Self::Cheapest => json!({"price": "asc"}),
            Self::Newest => json!({"indexed": "desc"}),
        }
    }
}

impl Page {
    // A listing can change between /search and /fetch. Do not mix the two
    // corruption states in either the visible rows or the price estimate.
    fn match_condition(&mut self, query: &Value) {
        let filters = &query["filters"]["misc_filters"]["filters"];
        let Some(expected) = filters["corrupted"]["option"].as_str() else {
            return;
        };
        self.result.retain(|row| {
            row.as_ref().is_some_and(|hit| {
                corrupted(&hit.item) == (expected == "true")
                    && !(filters["mirrored"]["option"] == "false"
                        && (hit.item["duplicated"] == true || hit.item["mirrored"] == true))
                    && !(filters["sanctified"]["option"] == "false"
                        && hit.item["sanctified"] == true)
            })
        });
    }

    fn prices(mut self, sort: Sort, ids: &[String], rates: &Rates) -> Vec<Price> {
        // Keep the search ranking even if /fetch returns rows in a different order.
        self.result.sort_by_key(|row| {
            row.as_ref()
                .and_then(|hit| ids.iter().position(|id| id == &hit.id))
                .unwrap_or(usize::MAX)
        });
        let mut prices: Vec<_> = self
            .result
            .into_iter()
            .flatten()
            .filter_map(|hit| {
                let mut price = hit.listing.price?;
                price.indexed = hit.listing.indexed.and_then(|date| date.parse().ok());
                price.account = hit
                    .listing
                    .account
                    .and_then(|a| a.name)
                    .filter(|n| !n.trim().is_empty());
                price.level = hit.item["ilvl"].as_u64().filter(|v| *v > 0);
                price.quality = quality(&hit.item);
                price.dps = hit.item["extended"]["dps"].as_f64().filter(|v| *v > 0.);
                price.corrupted = corrupted(&hit.item);
                price.description = description(&hit.item);
                price.exalted = rates
                    .get(&price.currency)
                    .map(|rate| price.amount * rate)
                    .filter(|value| value.is_finite());
                Some(price)
            })
            .collect();
        let newest = |a: &Price, b: &Price| b.indexed.cmp(&a.indexed);
        if sort == Sort::Newest {
            prices.sort_by(newest);
        } else if prices.iter().all(|p| p.exalted.is_some()) {
            prices.sort_by(|a, b| {
                a.exalted
                    .unwrap()
                    .total_cmp(&b.exalted.unwrap())
                    .then_with(|| newest(a, b))
            });
        } else if prices
            .windows(2)
            .all(|pair| pair[0].currency == pair[1].currency)
        {
            prices.sort_by(|a, b| a.amount.total_cmp(&b.amount).then_with(|| newest(a, b)));
        }
        // For mixed currencies with missing quotes, keep Trade's price order.
        prices
    }
}

fn corrupted(item: &Value) -> bool {
    item["corrupted"] == true || item["twiceCorrupted"] == true
}

/// Elapsed time is independent of the local UTC offset, including DST changes.
/// Return the next label change so the overlay can sleep between updates.
pub fn age(indexed: DateTime<Utc>, now: DateTime<Utc>) -> (String, Duration) {
    let elapsed = (now - indexed).to_std().unwrap_or_default();
    let minutes = elapsed.as_secs() / 60;
    let (label, step) = match minutes {
        0 => ("Только что".into(), 60),
        1..60 => (format!("{minutes} мин назад"), 60),
        60..1440 => (relative(minutes / 60, "ч", minutes % 60, "мин"), 60),
        _ => (
            relative(minutes / 1440, "дн.", minutes / 60 % 24, "ч"),
            3600,
        ),
    };
    let next = Duration::from_secs((elapsed.as_secs() / step + 1) * step);
    (label, next - elapsed)
}

fn relative(major: u64, unit: &str, minor: u64, subunit: &str) -> String {
    if minor == 0 {
        format!("{major} {unit} назад")
    } else {
        format!("{major} {unit} {minor} {subunit} назад")
    }
}

#[derive(Clone, Debug)]
pub struct Results {
    pub id: String,
    pub total: usize,
    pub prices: Vec<Price>,
    pub divine_rate: Option<f64>,
}

impl Results {
    // A native Divine quote stays in Divine, even when Scout is unavailable.
    pub fn native_divine(&self, minimum: bool) -> Option<f64> {
        if !self.prices.iter().all(|p| p.currency == "divine") {
            return None;
        }
        summarize(self.prices.iter().map(|p| p.amount).collect(), minimum)
    }

    pub fn lowest_exalted(&self) -> Option<f64> {
        let mut prices = self.prices.iter().map(|p| p.exalted);
        let first = prices.next()??;
        prices.try_fold(first, |min, price| Some(min.min(price?)))
    }

    pub fn median_exalted(&self) -> Option<f64> {
        let values = self
            .prices
            .iter()
            .map(|price| price.exalted)
            .collect::<Option<Vec<_>>>()?;
        summarize(values, false)
    }
}

fn summarize(mut values: Vec<f64>, minimum: bool) -> Option<f64> {
    if minimum {
        return values.into_iter().min_by(f64::total_cmp);
    }
    if values.len() < 3 {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    Some((values[values.len() / 2] + values[(values.len() - 1) / 2]) / 2.)
}

#[derive(PartialEq, Clone)]
pub struct Request {
    pub league: String,
    pub filters: Value,
    pub sort: Sort,
}

#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Loading,
    Done(Results),
    Error(String),
}

pub struct Search {
    pub state: State,
    generation: Arc<AtomicU64>,
    tx: mpsc::Sender<(u64, Request)>,
    rx: mpsc::Receiver<(u64, Result<Results, String>)>,
}

impl Search {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, jobs) = mpsc::channel::<(u64, Request)>();
        let (reply, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let latest = generation.clone();
        std::thread::spawn(move || {
            let client = crate::scout::client();
            let mut rates = RateCache::default();
            let mut next = Instant::now();
            let mut cache: Option<(Request, Instant, Results)> = None;
            while let Ok((id, request)) = jobs.recv() {
                if latest.load(Ordering::Relaxed) != id {
                    continue;
                }
                let result = if let Some((last, time, values)) = &cache
                    && *last == request
                    && time.elapsed() < Duration::from_secs(30)
                {
                    Ok(values.clone())
                } else if next.saturating_duration_since(Instant::now()) > SEARCH_INTERVAL {
                    Err(format!(
                        "Следующий запрос через {} с",
                        next.saturating_duration_since(Instant::now()).as_secs() + 1
                    ))
                } else if let Ok(client) = &client {
                    // A quick −10% after a search should still run once, without
                    // blocking the UI or requiring another click.
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                    if latest.load(Ordering::Relaxed) != id {
                        continue;
                    }
                    next = Instant::now() + SEARCH_INTERVAL;
                    let result = fetch(client, &request, &mut next, &mut rates);
                    if let Ok(values) = &result {
                        cache = Some((request, Instant::now(), values.clone()));
                    }
                    result
                } else {
                    Err("Нет подключения к Trade".into())
                };
                if reply.send((id, result)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            state: State::Idle,
            generation,
            tx,
            rx,
        }
    }

    pub fn reset(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.state = State::Idle;
    }

    pub fn start(&mut self, request: Request) {
        self.reset();
        self.state = State::Loading;
        let id = self.generation.load(Ordering::Relaxed);
        if self.tx.send((id, request)).is_err() {
            self.state = State::Error("Нет подключения к Trade".into());
        }
    }

    pub fn update(&mut self) -> Option<&Results> {
        while let Ok((id, result)) = self.rx.try_recv() {
            if id == self.generation.load(Ordering::Relaxed) {
                self.state = match result {
                    Ok(rows) => State::Done(rows),
                    Err(msg) => State::Error(msg),
                };
                if let State::Done(rows) = &self.state {
                    return Some(rows);
                }
                break;
            }
        }
        None
    }
}

fn cooldown(headers: &HeaderMap) -> u64 {
    let read = |key: &str| headers.get(key).and_then(|v| v.to_str().ok()).unwrap_or("");
    let mut wait = read("retry-after").parse::<u64>().unwrap_or_default();
    for rule in read("x-rate-limit-rules").split(',') {
        let key = format!("x-rate-limit-{}", rule.trim().to_ascii_lowercase());
        let limits = read(&key).split(',');
        let state = read(&format!("{key}-state")).split(',');
        for (limit, current) in limits.zip(state) {
            let numbers = |s: &str| {
                s.split(':')
                    .filter_map(|n| n.trim().parse::<u64>().ok())
                    .collect::<Vec<_>>()
            };
            if let ([max, period, _], [used, _, penalty]) =
                (&numbers(limit)[..], &numbers(current)[..])
            {
                wait = wait.max(*penalty);
                if used >= max {
                    wait = wait.max(*period);
                }
            }
        }
    }
    wait.min(86400)
}

fn checked(result: reqwest::Result<Response>, next: &mut Instant) -> Result<Response, String> {
    let r = result.map_err(|_| "Trade недоступен. Проверьте соединение.".to_string())?;
    let delay = cooldown(r.headers());
    *next = (*next).max(Instant::now() + Duration::from_secs(delay));
    match r.status().as_u16() {
        200 => Ok(r),
        429 => {
            *next = (*next).max(Instant::now() + Duration::from_secs(60));
            Err("Лимит Trade. Повторите позже.".into())
        }
        401 | 403 => Err("Требуется вход. Откройте Trade в браузере.".into()),
        400 => Err("Trade не принял фильтры. Проверьте базу и статы.".into()),
        _ => Err(format!("Trade: ошибка {}", r.status().as_u16())),
    }
}

fn fetch(
    client: &Client,
    request: &Request,
    next: &mut Instant,
    rates: &mut RateCache,
) -> Result<Results, String> {
    let mut url = Url::parse(API).unwrap();
    url.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .extend(["search", "poe2", &request.league]);
    // Let Trade select the right ten matches before ordering the fetched rows.
    let body = json!({"query":request.filters, "sort":request.sort.trade()});
    let found: Matches = checked(client.post(url).json(&body).send(), next)?
        .json()
        .map_err(|_| "Trade не вернул результаты")?;
    let mut rows = Results {
        id: found.id.clone(),
        total: found.total,
        prices: vec![],
        divine_rate: None,
    };
    if found.result.is_empty() {
        return Ok(rows);
    }
    let ids = &found.result[..found.result.len().min(10)];
    let mut url = Url::parse(API).unwrap();
    url.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .extend(["fetch", &ids.join(",")]);
    url.query_pairs_mut()
        .append_pair("query", &found.id)
        .append_pair("realm", "poe2");
    let mut page: Page = checked(client.get(url).send(), next)?
        .json()
        .map_err(|_| "Не удалось получить цены")?;
    page.match_condition(&request.filters);
    let rates = rates.get(client, &request.league);
    rows.divine_rate = rates.get("divine").copied();
    rows.prices = page.prices(request.sort, ids, rates);
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offer_description_marks_fractures_even_in_ordinary_searches() {
        let text = description(&json!({
            "baseType":"Vaal Mitts",
            "explicitMods":[
                {"description":"+90 to maximum Life","domain":"fractured"},
                {"description":"13% increased [Attack] Speed","flags":{"fractured":true}},
                {"description":"+10 to [Dexterity]"}
            ],
            "fracturedMods":["Gain 47 Life per enemy killed"]
        }));
        assert_eq!(
            text,
            "Vaal Mitts\n+90 to maximum Life (Fractured)\n13% increased Attack Speed (Fractured)\n+10 to Dexterity\nGain 47 Life per enemy killed (Fractured)"
        );
    }

    #[test]
    fn prices_ignore_changed_corruption_and_keep_weapon_dps() {
        let hits = json!({"result":[
            {"id":"a","item":{"corrupted":true},"listing":{"price":{"amount":5,"currency":"divine"}}},
            {"id":"b","item":{"extended":{"dps":162.5}},"listing":{"price":{"amount":45,"currency":"divine"}}},
            {"id":"c","item":{"twiceCorrupted":true},"listing":{"price":{"amount":10,"currency":"divine"}}},
            {"id":"d","item":{"duplicated":true},"listing":{"price":{"amount":12,"currency":"divine"}}}
        ]});
        let prices = |filters: Value| {
            let mut page: Page = serde_json::from_value(hits.clone()).unwrap();
            page.match_condition(&json!({"filters":{"misc_filters":{"filters":filters}}}));
            page.prices(Sort::Cheapest, &[], &Rates::new())
        };
        let craft = prices(json!({"corrupted":{"option":"false"},"mirrored":{"option":"false"}}));
        assert_eq!(craft.len(), 1);
        assert_eq!(craft[0].amount, 45.);
        assert_eq!(craft[0].dps, Some(162.5));
        let bad = prices(json!({"corrupted":{"option":"true"}}));
        assert_eq!(bad.len(), 2);
        assert!(bad.iter().all(|p| p.corrupted));
        assert_eq!(prices(json!({})).len(), 4);
    }

    #[test]
    fn quality_supports_catalysts_and_unmodified_gems() {
        let ring = json!({"properties":[
            {"type":109,"name":"Ring"},
            {"type":6,"name":"Quality (Physical Modifiers)","values":[["+18%",1]]}
        ]});
        assert_eq!(quality(&ring), Some(18));
        assert_eq!(
            quality(&json!({"frameType":4,"properties":[{"type":5,"name":"Level"}]})),
            Some(0)
        );
        assert_eq!(
            quality(&json!({"properties":[{"type":109,"name":"Belt"}]})),
            None
        );
        assert_eq!(
            quality(&json!({"frameType":5,"properties":[{"type":32}]})),
            None
        );
    }

    #[test]
    fn seller_and_item_stay_with_price_after_sorting() {
        let page:Page = serde_json::from_value(json!({"result":[
            {"id":"expensive", "listing":{"account":{"name":"Ice#1234","lastCharacterName":"Tank"},"price":{"amount":2,"currency":"divine"}},
                "item":{"name":"Cataclysm Talons","baseType":"Hardened Bracers","ilvl":82,
                    "properties":[{"name":"[Quality]","type":6,"values":[["+18%",1]]}],
                    "implicitMods":["+15% to [Resistances|Cold Resistance]"],"explicitMods":[{"description":"+35 to [Dexterity]"}]}},
            {"id":"cheapest", "listing":{"price":{"amount":1,"currency":"divine"}},
                "item":{"properties":[{"type":17,"values":[["343",1]]}]}},
            {"id":"other", "listing":{"account":{"name":"   "},"price":{"amount":3,"currency":"divine"}}}
        ]})).unwrap();
        let rows = page.prices(Sort::Cheapest, &[], &Rates::new());
        assert_eq!(rows[0].quality, Some(0));
        assert!(rows[0].account.is_none());
        assert_eq!(rows[1].account.as_deref(), Some("Ice#1234"));
        assert_eq!(rows[1].level, Some(82));
        assert_eq!(rows[1].quality, Some(18));
        assert_eq!(
            rows[1].description,
            "Cataclysm Talons\nHardened Bracers\n+15% to Cold Resistance\n+35 to Dexterity"
        );
        assert!(rows[2].account.is_none());
        assert!(rows[2].quality.is_none());
        assert!(rows[2].level.is_none());
    }

    #[test]
    fn newest_first_even_with_offsets_and_missing_timestamps() {
        let hit = |amount, indexed: Option<&str>| json!({"id":"test", "listing":{"price":{"amount":amount,"currency":"divine"}, "indexed":indexed}});
        let page: Page = serde_json::from_value(json!({"result":[
            hit(1, Some("2026-12-26T14:00:00+03:00")),
            hit(2, None),
            null,
            hit(3, Some("2026-12-26T11:01:00Z")),
            hit(4, Some("invalid")),
            hit(5, Some("2026-12-26T06:00:30-05:00")),
            {"id":"gone", "listing":{"price":null}}
        ]}))
        .unwrap();
        assert_eq!(Sort::Newest.trade(), json!({"indexed":"desc"}));
        let prices = page.prices(Sort::Newest, &[], &Rates::new());
        assert_eq!(
            prices.iter().map(|p| p.amount).collect::<Vec<_>>(),
            [3., 5., 1., 2., 4.]
        );
    }

    #[test]
    fn cheapest_and_median_use_the_same_league_rates() {
        let hit = |currency: &str, amount: f64, minute: u8| {
            json!({"id":minute.to_string(), "listing":{
                "price":{"amount":amount,"currency":currency},
                "indexed":format!("2026-12-26T14:{minute:02}:00Z")
            }})
        };
        let page: Page = serde_json::from_value(json!({"result":[
            hit("divine", 1., 5), hit("chaos", 2., 3), hit("exalted", 40., 1),
            hit("exalted", 2., 2), hit("chaos", 1., 6), hit("exalted", 2., 4),
            hit("divine", 0.1, 7)
        ]}))
        .unwrap();
        assert_eq!(Sort::default().trade(), json!({"price":"asc"}));
        let rates = Rates::from([
            ("exalted".into(), 1.),
            ("chaos".into(), 15.),
            ("divine".into(), 350.),
        ]);
        let prices = page.prices(Sort::default(), &[], &rates);
        let rows: Vec<_> = prices
            .iter()
            .map(|p| (p.currency.as_str(), p.amount))
            .collect();
        assert_eq!(
            rows,
            [
                ("exalted", 2.),
                ("exalted", 2.),
                ("chaos", 1.),
                ("chaos", 2.),
                ("divine", 0.1),
                ("exalted", 40.),
                ("divine", 1.)
            ]
        );
        assert!(prices[0].indexed > prices[1].indexed);
        let result = Results {
            id: String::new(),
            total: prices.len(),
            divine_rate: rates.get("divine").copied(),
            prices,
        };
        assert_eq!(result.median_exalted(), Some(30.));
        assert_eq!(result.lowest_exalted(), Some(2.));
    }

    #[test]
    fn changing_league_rates_can_reverse_the_order() {
        let hits = json!({"result":[
            {"id":"a","listing":{"price":{"amount":40,"currency":"exalted"}}},
            {"id":"b","listing":{"price":{"amount":1,"currency":"chaos"}}},
            {"id":"c","listing":{"price":{"amount":5,"currency":"vaal"}}}
        ]});
        for (chaos, order) in [
            (15.68, ["chaos", "vaal", "exalted"]),
            (45., ["vaal", "exalted", "chaos"]),
        ] {
            let rates = Rates::from([
                ("exalted".into(), 1.),
                ("chaos".into(), chaos),
                ("vaal".into(), 6.),
            ]);
            let page: Page = serde_json::from_value(hits.clone()).unwrap();
            let prices = page.prices(Sort::default(), &[], &rates);
            assert_eq!(
                prices
                    .iter()
                    .map(|p| p.currency.as_str())
                    .collect::<Vec<_>>(),
                order
            );
        }
    }

    #[test]
    fn missing_rates_preserve_trade_ranking_and_skip_median() {
        let page: Page = serde_json::from_value(json!({"result":[
            {"id":"b","listing":{"price":{"amount":40,"currency":"exalted"}}},
            {"id":"c","listing":{"price":{"amount":1,"currency":"divine"}}},
            {"id":"a","listing":{"price":{"amount":1,"currency":"unknown"}}}
        ]}))
        .unwrap();
        let ids = ["a".into(), "b".into(), "c".into()];
        let rates = Rates::from([("exalted".into(), 1.), ("divine".into(), 350.)]);
        let prices = page.prices(Sort::Cheapest, &ids, &rates);
        assert_eq!(
            prices
                .iter()
                .map(|p| p.currency.as_str())
                .collect::<Vec<_>>(),
            ["unknown", "exalted", "divine"]
        );
        let result = Results {
            id: String::new(),
            total: prices.len(),
            divine_rate: rates.get("divine").copied(),
            prices,
        };
        assert_eq!(result.median_exalted(), None);
    }

    #[test]
    fn relative_time_and_next_change() {
        let now = "2026-12-26T13:00:00Z".parse::<DateTime<Utc>>().unwrap();
        for (seconds, label, until) in [
            (-10, "Только что", 60),
            (59, "Только что", 1),
            (60, "1 мин назад", 60),
            (3599, "59 мин назад", 1),
            (3600, "1 ч назад", 60),
            (3785, "1 ч 3 мин назад", 55),
            (86400, "1 дн. назад", 3600),
            (90001, "1 дн. 1 ч назад", 3599),
        ] {
            let indexed = now - chrono::TimeDelta::seconds(seconds);
            assert_eq!(
                age(indexed, now),
                (label.into(), Duration::from_secs(until))
            );
        }
    }

    #[test]
    fn respects_longest_window_and_retry_after() {
        let mut h = HeaderMap::new();
        h.insert("x-rate-limit-rules", "Ip".parse().unwrap());
        h.insert("x-rate-limit-ip", "5:10:60,15:60:300".parse().unwrap());
        h.insert("x-rate-limit-ip-state", "3:10:0,15:60:0".parse().unwrap());
        assert_eq!(cooldown(&h), 60);
        h.insert("retry-after", "85".parse().unwrap());
        assert_eq!(cooldown(&h), 85);
    }

    #[test]
    #[ignore = "one real search on the PoE 2 trade site"]
    fn live_trade_search() {
        use crate::{
            config::{Currency, TradeMode},
            item::Parser,
            trade,
        };
        let mut item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        item.relax_selected();
        let req = Request {
            league: "Conquerors of Wraeclast".into(),
            filters: trade::query(
                &item,
                &trade::Filters::default(),
                Currency::ExaltedDivine,
                TradeMode::default(),
            ),
            sort: Sort::default(),
        };
        let result = fetch(
            &crate::scout::client().unwrap(),
            &req,
            &mut Instant::now(),
            &mut RateCache::default(),
        )
        .unwrap();
        println!(
            "{} matches, {} prices, {} accounts",
            result.total,
            result.prices.len(),
            result.prices.iter().filter(|p| p.account.is_some()).count()
        );
        assert!(
            result
                .prices
                .is_sorted_by(|a, b| a.exalted.unwrap() <= b.exalted.unwrap())
        );
        assert!(
            result
                .prices
                .iter()
                .all(|p| matches!(p.currency.as_str(), "exalted" | "divine"))
        );
    }
}
