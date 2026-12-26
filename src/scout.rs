use eframe::egui;
use reqwest::{Url, blocking::Client};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

const LEAGUES: &str = "https://api.poe2scout.com/poe2/Leagues";
const TTL: Duration = Duration::from_secs(300);

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct League {
    pub value: String,
    pub is_current: bool,
    pub base_currency_api_id: String,
    pub divine_price: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Response {
    item_id: u32,
    current_price: Option<f64>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Key(pub String, pub u32);

pub enum Event {
    Leagues(Result<Vec<League>, String>),
    Quote(Key, Result<f64, String>),
}

pub struct Scout {
    pub events: Receiver<Event>,
    requests: Sender<Option<Key>>,
}

pub fn client() -> Result<Client, reqwest::Error> {
    Client::builder()
        .user_agent(concat!(
            "ReactivePoe2Checker/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/Izarych/ReactivePoe2Checker)"
        ))
        .timeout(Duration::from_secs(7))
        .build()
}

fn leagues(client: &Client) -> Result<Vec<League>, String> {
    let mut list = client
        .get(LEAGUES)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json::<Vec<League>>())
        .map_err(|_| "Не удалось получить лиги POE2 Scout")?;
    list.retain(|l| l.is_current || matches!(l.value.as_str(), "Standard" | "Hardcore"));
    list.sort_by_key(|l| (!l.is_current, l.value.starts_with("HC ")));
    if list.is_empty() {
        return Err("Не найдены активные лиги".into());
    }
    Ok(list)
}

fn price(client: &Client, Key(league, id): &Key) -> Result<f64, String> {
    let mut url = Url::parse(LEAGUES).unwrap();
    url.path_segments_mut()
        .unwrap()
        .extend([league, "Items", &id.to_string()]);
    let response: Response = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json())
        .map_err(|_| "POE2 Scout сейчас недоступен")?;
    response
        .current_price
        .filter(|p| response.item_id == *id && p.is_finite() && *p > 0.0)
        .ok_or_else(|| "Для этого предмета нет цены".into())
}

impl Scout {
    pub fn new(ctx: egui::Context) -> Self {
        let (requests, jobs) = mpsc::channel::<Option<Key>>();
        let (reply, events) = mpsc::channel();
        std::thread::spawn(move || {
            let mut cache: HashMap<Key, (Instant, f64)> = HashMap::new();
            let Ok(client) = client() else {
                let _ = reply.send(Event::Leagues(Err(
                    "Не удалось запустить HTTP-клиент".into()
                )));
                ctx.request_repaint();
                return;
            };
            while let Ok(job) = jobs.recv() {
                // Skip superseded items when a player rapidly checks several drops.
                let job = jobs.try_iter().last().unwrap_or(job);
                let event = match job {
                    None => Event::Leagues(leagues(&client)),
                    Some(key) => {
                        cache.retain(|_, (time, _)| time.elapsed() < TTL);
                        let quote = if let Some((_, p)) = cache.get(&key) {
                            Ok(*p)
                        } else {
                            let result = price(&client, &key);
                            if let Ok(p) = result {
                                cache.insert(key.clone(), (Instant::now(), p));
                            }
                            result
                        };
                        Event::Quote(key, quote)
                    }
                };
                if reply.send(event).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { events, requests }
    }

    pub fn fetch(&self, job: Option<Key>) {
        let _ = self.requests.send(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the public POE2 Scout API"]
    fn live_league_and_quotes() {
        let client = client().unwrap();
        let all = leagues(&client).unwrap();
        let league = &all[0];
        for id in [22, 291] {
            let value = price(&client, &Key(league.value.clone(), id)).unwrap();
            println!(
                "{}: {id} = {value} {}",
                league.value, league.base_currency_api_id
            );
            assert!(value > 0.0);
        }
    }
}
