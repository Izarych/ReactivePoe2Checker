use crate::{
    config::{Currency, TradeMode},
    item::Item,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use flate2::{Compression, write::GzEncoder};
use reqwest::Url;
use serde_json::{Value, json};
use std::io::Write;

pub fn query(item: &Item, exact_base: bool, currency: Currency, mode: TradeMode) -> Value {
    let mut fields = json!({});
    let mut stats = Vec::new();
    for stat in item.stats.iter().filter(|s| s.selected) {
        let value = stat.min.map_or_else(|| json!({}), |v| json!({"min": v}));
        if let Some((group, key)) = stat.id.split_once('.')
            && group.ends_with("_filters")
        {
            fields[group]["filters"][key] = value;
        } else {
            stats.push(json!({"id": stat.id, "value": value, "disabled": false}));
        }
    }
    if item.corrupted {
        fields["misc_filters"]["filters"]["corrupted"] = json!({"option": "true"});
    }
    if currency != Currency::Equivalent {
        fields["trade_filters"]["filters"]["price"] = json!({"option": currency.trade().0});
    }
    if !exact_base && let Some(category) = &item.category {
        fields["type_filters"]["filters"]["category"] = json!({"option":category});
    }
    if matches!(item.rarity.as_str(), "Magic" | "Rare" | "Normal" | "Unique") {
        fields["type_filters"]["filters"]["rarity"] = json!({"option":item.rarity.to_lowercase()});
    }
    let mut query = json!({
        "status": {"option": mode.status()},
        "stats": [{"type":"and","filters":stats}],
        "filters": fields
    });
    if let Some(name) = &item.unique {
        query["name"] = json!(name);
    }
    if exact_base {
        query["type"] = json!(item.base);
    }
    // The browser share link takes the filters directly, without a "query"
    // wrapper or sorting directives.
    query
}

/// A shareable search link for the user's browser. No session tokens or
/// requests to the Trade site's internal API are needed.
pub fn link(league: &str, query: &Value) -> String {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(query.to_string().as_bytes()).unwrap();
    let search = URL_SAFE_NO_PAD.encode(encoder.finish().unwrap());
    result_link(league, &search)
}

pub fn result_link(league: &str, search: &str) -> String {
    let mut url = Url::parse("https://pathofexile2.com/trade/search/poe2").unwrap();
    url.path_segments_mut().unwrap().extend([league, search]);
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Parser;
    use std::io::Read;

    #[test]
    fn all_trade_statuses_round_trip_in_display_order() {
        let item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        let expected = ["available", "securable", "onlineleague", "online", "any"];
        for (mode, status) in TradeMode::ALL.into_iter().zip(expected) {
            let saved = serde_json::to_string(&mode).unwrap();
            let restored = serde_json::from_str::<TradeMode>(&saved).unwrap();
            let filters = query(&item, true, Currency::Equivalent, restored);
            assert_eq!(filters["status"]["option"], status);
        }
    }

    #[test]
    fn link_round_trips_only_selected_mods() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        assert_eq!(item.stats.iter().filter(|s| s.selected).count(), 3);
        assert_eq!(item.stats[0].id, "implicit.stat_2923486259");
        assert!(!item.stats[0].selected);
        for stat in &mut item.stats {
            stat.selected = stat.id == "explicit.stat_3299347043";
            stat.min = Some(68.0);
        }
        let url = link(
            "Test League",
            &query(&item, true, Currency::Divine, TradeMode::InPerson),
        );
        assert!(url.starts_with("https://pathofexile2.com/trade/search/poe2/Test%20League/H4sI"));
        let data = URL_SAFE_NO_PAD
            .decode(url.rsplit('/').next().unwrap())
            .unwrap();
        let mut json = String::new();
        flate2::read::GzDecoder::new(&data[..])
            .read_to_string(&mut json)
            .unwrap();
        let req: Value = serde_json::from_str(&json).unwrap();
        let filters = req["stats"][0]["filters"].as_array().unwrap();
        assert_eq!(filters.len(), 1);
        assert_eq!(filters[0]["value"]["min"], 68.0);
        assert_eq!(req["type"], "Amethyst Ring");
        assert_eq!(req["status"]["option"], "online");
        assert_eq!(
            req["filters"]["trade_filters"]["filters"]["price"]["option"],
            "divine"
        );
        assert!(req["name"].is_null());
        let wide = query(&item, false, Currency::Equivalent, TradeMode::default());
        assert_eq!(wide["status"]["option"], "securable");
        assert!(wide["type"].is_null());
        assert!(wide["filters"]["trade_filters"].is_null());
        assert_eq!(
            wide["filters"]["type_filters"]["filters"]["category"]["option"],
            "accessory.ring"
        );
    }

    #[test]
    fn official_demo_link() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        item.relax_selected();
        assert_eq!(item.stats[0].min, Some(12.));
        let search = query(
            &item,
            true,
            Currency::ExaltedDivine,
            TradeMode::InstantBuyout,
        );
        let url = link("Conquerors of Wraeclast", &search);
        println!("{url}");
        assert!(url.len() < 2048);
        assert_eq!(
            search["filters"]["type_filters"]["filters"]["rarity"]["option"],
            "rare"
        );
        assert_eq!(
            search["filters"]["trade_filters"]["filters"]["price"]["option"],
            "exalted_divine"
        );
        let stats = &search["stats"][0]["filters"];
        assert_eq!(stats[0]["id"], "explicit.stat_3299347043");
        assert_eq!(stats[0]["value"]["min"], 76.);
        assert_eq!(stats[1]["id"], "explicit.stat_3372524247");
        assert_eq!(stats[1]["value"]["min"], 36.);
        assert_eq!(stats[2]["id"], "explicit.stat_4220027924");
        assert_eq!(stats[2]["value"]["min"], 34.);
    }
}
