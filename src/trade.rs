use crate::{
    config::{Currency, TradeMode},
    item::Item,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use flate2::{Compression, write::GzEncoder};
use reqwest::Url;
use serde_json::{Value, json};
use std::io::Write;

pub const LISTED: [(&str, &str); 10] = [
    ("", "За всё время"),
    ("1hour", "За час"),
    ("3hours", "За 3 часа"),
    ("12hours", "За 12 часов"),
    ("1day", "За сутки"),
    ("3days", "За 3 дня"),
    ("1week", "За неделю"),
    ("2weeks", "За 2 недели"),
    ("1month", "За месяц"),
    ("2months", "За 2 месяца"),
];

#[derive(Default)]
pub struct Filters {
    pub whole_class: bool,
    pub rarity: Option<&'static str>,
    pub listed: usize,
}

impl Filters {
    pub fn rarity<'a>(&self, item: &'a Item) -> &'a str {
        self.rarity.unwrap_or(&item.rarity)
    }

    pub fn set_rarity(&mut self, item: &mut Item, rarity: &'static str) {
        self.rarity = Some(rarity);
        // A magic or normal base cannot match a rare item's full affix set.
        // Keep the user's level, socket and defence requirements.
        if matches!(rarity, "Magic" | "Normal") {
            for stat in item.stats.iter_mut().chain(&mut item.details) {
                if !stat.id.contains("_filters.") {
                    stat.selected = false;
                }
            }
        }
    }
}

pub fn query(item: &Item, filters: &Filters, currency: Currency, mode: TradeMode) -> Value {
    let mut fields = json!({});
    let mut stats = Vec::new();
    for stat in item
        .stats
        .iter()
        .chain(&item.details)
        .filter(|s| s.selected)
    {
        let mut value = stat.min.map_or_else(|| json!({}), |v| json!({"min": v}));
        if let Some(max) = stat.max {
            value["max"] = json!(max);
        }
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
    if filters.listed > 0 {
        fields["trade_filters"]["filters"]["indexed"] = json!({"option":LISTED[filters.listed].0});
    }
    let exact_base = !filters.whole_class || item.category.is_none();
    if !exact_base && let Some(category) = &item.category {
        fields["type_filters"]["filters"]["category"] = json!({"option":category});
    }
    let rarity = filters.rarity(item);
    if matches!(rarity, "Magic" | "Rare" | "Normal" | "Unique") {
        fields["type_filters"]["filters"]["rarity"] = json!({"option":rarity.to_lowercase()});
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
    fn switching_rarity_and_base_keeps_level_and_listing_filters() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/talons.txt"))
            .unwrap();
        let mut opts = Filters::default();
        let search = |item: &Item, opts: &Filters| {
            query(
                item,
                opts,
                Currency::ExaltedDivine,
                TradeMode::InstantBuyout,
            )
        };
        let original = search(&item, &opts);
        assert_eq!(original["type"], "Hardened Bracers");
        assert_eq!(
            original["filters"]["type_filters"]["filters"],
            json!({"rarity":{"option":"rare"}})
        );
        assert_eq!(
            original["stats"][0]["filters"][0]["value"],
            json!({"min":144.})
        );
        for detail in &mut item.details {
            detail.selected = true;
            if detail.id == crate::item::ILVL {
                detail.max = Some(85.);
            } else if detail.id == crate::item::QUALITY {
                detail.min = Some(15.);
                detail.max = Some(20.);
            }
        }
        opts.listed = 4;
        opts.whole_class = true;
        opts.set_rarity(&mut item, "Magic");
        let magic = search(&item, &opts);
        assert_eq!(item.rarity, "Rare");
        assert!(magic["type"].is_null());
        assert_eq!(magic["stats"][0]["filters"], json!([]));
        assert_eq!(
            magic["filters"]["type_filters"]["filters"],
            json!({
                "rarity":{"option":"magic"}, "category":{"option":"armour.gloves"},
                "ilvl":{"min":82.,"max":85.}, "quality":{"min":15.,"max":20.}
            })
        );
        assert_eq!(
            magic["filters"]["equipment_filters"]["filters"],
            json!({"ev":{"min":343.},"rune_sockets":{"min":1.}})
        );
        assert_eq!(
            magic["filters"]["req_filters"]["filters"]["lvl"],
            json!({"max":65.})
        );
        assert_eq!(
            magic["filters"]["trade_filters"]["filters"],
            json!({"indexed":{"option":"1day"},"price":{"option":"exalted_divine"}})
        );
        opts.set_rarity(&mut item, "Any");
        assert!(search(&item, &opts)["filters"]["type_filters"]["filters"]["rarity"].is_null());
        item.select_best();
        assert_eq!(search(&item, &Filters::default()), original);
    }

    #[test]
    fn total_resistance_replaces_individual_filters_and_relaxes_independently_of_ilvl() {
        use crate::item::{ILVL, TOTAL_RES};
        let mut item = Parser::default()
            .parse(include_str!("../examples/talons.txt"))
            .unwrap();
        for detail in &mut item.details {
            detail.selected = matches!(detail.id.as_str(), TOTAL_RES | ILVL);
        }
        item.use_total_resistance();
        item.stats[2].max = Some(155.);
        let search = |item: &Item| {
            query(
                item,
                &Filters::default(),
                Currency::default(),
                TradeMode::default(),
            )
        };
        let initial = search(&item);
        assert_eq!(
            initial["stats"][0]["filters"],
            json!([
                {"id":"explicit.stat_3299347043","value":{"min":144.,"max":155.},"disabled":false},
                {"id":TOTAL_RES,"value":{"min":63.},"disabled":false}
            ])
        );
        item.stats[2].selected = false;
        assert!(item.can_relax());
        item.relax_selected();
        let relaxed = search(&item);
        assert_eq!(relaxed["stats"][0]["filters"][0]["value"]["min"], 56.);
        assert_eq!(
            relaxed["filters"]["type_filters"]["filters"]["ilvl"],
            json!({"min":82.})
        );
    }

    #[test]
    fn all_trade_statuses_round_trip_in_display_order() {
        let item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        let expected = ["available", "securable", "onlineleague", "online", "any"];
        for (mode, status) in TradeMode::ALL.into_iter().zip(expected) {
            let saved = serde_json::to_string(&mode).unwrap();
            let restored = serde_json::from_str::<TradeMode>(&saved).unwrap();
            let filters = query(&item, &Filters::default(), Currency::Equivalent, restored);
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
        let quality = item
            .details
            .iter_mut()
            .find(|s| s.id == crate::item::QUALITY)
            .unwrap();
        quality.selected = true;
        quality.min = Some(15.);
        quality.max = Some(19.);
        let url = link(
            "Test League",
            &query(
                &item,
                &Filters::default(),
                Currency::Divine,
                TradeMode::InPerson,
            ),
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
            req["filters"]["type_filters"]["filters"]["quality"],
            json!({"min":15.,"max":19.})
        );
        assert_eq!(
            req["filters"]["trade_filters"]["filters"]["price"]["option"],
            "divine"
        );
        assert!(req["name"].is_null());
        let wide = query(
            &item,
            &Filters {
                whole_class: true,
                ..Default::default()
            },
            Currency::Equivalent,
            TradeMode::default(),
        );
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
            &Filters::default(),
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
