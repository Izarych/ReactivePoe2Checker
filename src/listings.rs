//! One explicit search fetches at most one page of ten listings.
use eframe::egui;
use reqwest::{
    Url,
    blocking::{Client, Response},
    header::HeaderMap,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::mpsc,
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
    listing: Listing,
}
#[derive(Deserialize)]
struct Listing {
    price: Option<Price>,
    indexed: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Price {
    pub amount: f64,
    pub currency: String,
    #[serde(skip)]
    pub time: String,
}

#[derive(Clone, Debug)]
pub struct Results {
    pub id: String,
    pub total: usize,
    pub prices: Vec<Price>,
}

impl Results {
    pub fn median_exalted(&self, divine: Option<f64>) -> Option<f64> {
        let mut values = self
            .prices
            .iter()
            .filter_map(|price| match price.currency.as_str() {
                "exalted" => Some(price.amount),
                "divine" => divine.map(|rate| price.amount * rate),
                _ => None,
            })
            .collect::<Vec<_>>();
        if values.len() < 3 || values.len() != self.prices.len() {
            return None;
        }
        values.sort_unstable_by(f64::total_cmp);
        Some((values[values.len() / 2] + values[(values.len() - 1) / 2]) / 2.)
    }
}

#[derive(PartialEq, Clone)]
pub struct Request {
    pub league: String,
    pub filters: Value,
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
    generation: u64,
    tx: mpsc::Sender<(u64, Request)>,
    rx: mpsc::Receiver<(u64, Result<Results, String>)>,
}

impl Search {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, jobs) = mpsc::channel::<(u64, Request)>();
        let (reply, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let client = crate::scout::client();
            let mut next = Instant::now();
            let mut cache: Option<(Request, Instant, Results)> = None;
            while let Ok((id, request)) = jobs.recv() {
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
                    next = Instant::now() + SEARCH_INTERVAL;
                    let result = fetch(client, &request, &mut next);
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
            generation: 0,
            tx,
            rx,
        }
    }

    pub fn reset(&mut self) {
        self.generation += 1;
        self.state = State::Idle;
    }

    pub fn start(&mut self, request: Request) {
        self.reset();
        self.state = State::Loading;
        if self.tx.send((self.generation, request)).is_err() {
            self.state = State::Error("Нет подключения к Trade".into());
        }
    }

    pub fn update(&mut self) {
        while let Ok((id, result)) = self.rx.try_recv() {
            if id == self.generation {
                self.state = match result {
                    Ok(rows) => State::Done(rows),
                    Err(msg) => State::Error(msg),
                };
            }
        }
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

fn fetch(client: &Client, request: &Request, next: &mut Instant) -> Result<Results, String> {
    let mut url = Url::parse(API).unwrap();
    url.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .extend(["search", "poe2", &request.league]);
    let body = json!({"query":request.filters, "sort":{"price":"asc"}});
    let found: Matches = checked(client.post(url).json(&body).send(), next)?
        .json()
        .map_err(|_| "Trade не вернул результаты")?;
    let mut rows = Results {
        id: found.id.clone(),
        total: found.total,
        prices: vec![],
    };
    if found.result.is_empty() {
        return Ok(rows);
    }
    let ids = found
        .result
        .into_iter()
        .take(10)
        .collect::<Vec<_>>()
        .join(",");
    let mut url = Url::parse(API).unwrap();
    url.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .extend(["fetch", &ids]);
    url.query_pairs_mut()
        .append_pair("query", &found.id)
        .append_pair("realm", "poe2");
    let page: Page = checked(client.get(url).send(), next)?
        .json()
        .map_err(|_| "Не удалось получить цены")?;
    for hit in page.result.into_iter().flatten() {
        if let Some(mut price) = hit.listing.price {
            price.time = hit.listing.indexed;
            rows.prices.push(price);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparable_prices_have_one_unit() {
        let mut result = Results {
            id: String::new(),
            total: 3,
            prices: vec![],
        };
        for (amount, currency) in [(1., "divine"), (100., "exalted"), (10., "exalted")] {
            result.prices.push(Price {
                amount,
                currency: currency.into(),
                time: String::new(),
            });
        }
        assert_eq!(result.median_exalted(Some(350.)), Some(100.));
        assert_eq!(result.median_exalted(None), None);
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
        use crate::{config::Currency, item::Parser, trade};
        let mut item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        item.relax_selected();
        let req = Request {
            league: "Conquerors of Wraeclast".into(),
            filters: trade::query(&item, true, Currency::ExaltedDivine),
        };
        let result = fetch(&crate::scout::client().unwrap(), &req, &mut Instant::now()).unwrap();
        println!("{} matches, {:?}", result.total, result.prices);
        assert!(
            result
                .prices
                .iter()
                .all(|p| matches!(p.currency.as_str(), "exalted" | "divine"))
        );
    }
}
