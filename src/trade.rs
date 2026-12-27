use crate::{
    config::{Currency, TradeMode},
    item::{Item, Pricing, SearchStat},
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
    class_override: Option<bool>,
    pub rarity: Option<&'static str>,
    pub listed: usize,
    pub any_corruption: bool,
    pub regular_search: bool,
    pub min_stock: u32,
}

impl Filters {
    pub fn whole_class(&self, item: &Item) -> bool {
        if item.category.is_none() || item.unique.is_some() {
            return false;
        }
        self.class_override.unwrap_or_else(|| {
            item.pricing == Pricing::Quick && item.rarity == "Rare" && item.is_equipment()
        })
    }

    pub fn toggle_base(&mut self, item: &Item) {
        self.class_override = Some(!self.whole_class(item));
    }

    pub fn preset(&mut self, item: &mut Item, mode: Option<Pricing>) {
        self.class_override = None;
        self.rarity = None;
        self.any_corruption = false;
        if let Some(mode) = mode {
            item.select_mode(mode);
        } else {
            item.select_best();
        }
    }

    pub fn rarity<'a>(&self, item: &'a Item) -> &'a str {
        self.rarity.unwrap_or(&item.rarity)
    }

    pub fn set_rarity(&mut self, item: &mut Item, rarity: &'static str) {
        self.rarity = Some(rarity);
        // A magic or normal base cannot match a rare item's full affix set.
        // Keep the user's level, socket and defence requirements.
        if matches!(rarity, "Magic" | "Normal") {
            for stat in item.stats.iter_mut().chain(&mut item.details) {
                if !stat.id.contains("_filters.") && !stat.is_skill() {
                    stat.selected = false;
                }
            }
        }
    }
}

// A bulk order must name its payment currencies and cannot trade a currency
// for itself. Leave the saved preference for ordinary item searches untouched.
pub fn payment(want: &str, currency: Currency) -> Currency {
    match (want, currency) {
        ("exalted", Currency::Equivalent | Currency::ExaltedDivine | Currency::Exalted) => {
            Currency::Divine
        }
        ("divine", Currency::Equivalent | Currency::ExaltedDivine | Currency::Divine) => {
            Currency::Exalted
        }
        (_, Currency::Equivalent) => Currency::ExaltedDivine,
        _ if currency.trade().0 == want => Currency::Exalted,
        _ => currency,
    }
}

pub fn query(item: &Item, filters: &Filters, currency: Currency, mode: TradeMode) -> Value {
    if !filters.regular_search
        && let Some(want) = item.exchange_id()
    {
        let have = match payment(want, currency) {
            Currency::ExaltedDivine => json!(["exalted", "divine"]),
            single => json!([single.trade().0]),
        };
        return json!({
            "status":{"option":"online"}, "want":[want], "have":have,
            "minimum":filters.min_stock.max(1)
        });
    }
    let mut fields = json!({});
    let mut stats = Vec::new();
    for stat in item.selected_modifiers().into_iter().chain(
        item.details
            .iter()
            .filter(|s| s.selected)
            .map(SearchStat::from),
    ) {
        let (min, max) = if stat.inverted {
            (stat.max.map(|v| -v), stat.min.map(|v| -v))
        } else {
            (stat.min, stat.max)
        };
        let mut value = min.map_or_else(|| json!({}), |v| json!({"min": v}));
        if let Some(max) = max {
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
    if item.filter_corruption() && !filters.any_corruption {
        let misc = &mut fields["misc_filters"]["filters"];
        misc["corrupted"] = json!({"option": item.corrupted.to_string()});
        if item.pricing == Pricing::Craft {
            misc["mirrored"] = json!({"option": "false"});
            misc["sanctified"] = json!({"option": "false"});
        }
    }
    if currency != Currency::Equivalent {
        fields["trade_filters"]["filters"]["price"] = json!({"option": currency.trade().0});
    }
    if filters.listed > 0 {
        fields["trade_filters"]["filters"]["indexed"] = json!({"option":LISTED[filters.listed].0});
    }
    let exact_base = !filters.whole_class(item);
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
    result_link(league, &search, query)
}

pub fn endpoint(query: &Value) -> &'static str {
    if query["want"].is_array() {
        "exchange"
    } else {
        "search"
    }
}

pub fn result_link(league: &str, search: &str, query: &Value) -> String {
    let mut url = Url::parse("https://pathofexile2.com/trade").unwrap();
    url.path_segments_mut()
        .unwrap()
        .extend([endpoint(query), "poe2", league, search]);
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Parser;
    use std::io::Read;

    fn search(item: &Item, opts: &Filters) -> Value {
        query(
            item,
            opts,
            Currency::ExaltedDivine,
            TradeMode::InstantBuyout,
        )
    }

    #[test]
    fn chronal_sceptre_craft_matches_base_spirit_sockets_and_skill() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/chronal-sceptre.txt"))
            .unwrap();
        let mut opts = Filters::default();
        assert_eq!(item.pricing, Pricing::Craft);
        assert_eq!(item.stats.len(), 4);
        assert!(item.stats.iter().all(|s| !s.selected));
        let q = search(&item, &opts);
        assert_eq!(q["type"], "Chronal Sceptre");
        assert_eq!(
            q["filters"]["type_filters"]["filters"],
            json!({"rarity":{"option":"magic"},"ilvl":{"min":82.}})
        );
        assert_eq!(
            q["filters"]["equipment_filters"]["filters"],
            json!({"rune_sockets":{"min":2.},"spirit":{"min":137.}})
        );
        assert_eq!(
            q["stats"][0]["filters"],
            json!([{"id":"skill.transience","value":{"min":19.},"disabled":false}])
        );
        assert!(!item.can_relax());
        let spirit = item
            .details
            .iter_mut()
            .find(|s| s.id == crate::item::SPIRIT)
            .unwrap();
        spirit.min = Some(120.);
        spirit.max = Some(150.);
        item.details
            .iter_mut()
            .find(|s| s.is_skill())
            .unwrap()
            .selected = false;
        let tuned = search(&item, &opts);
        assert_eq!(
            tuned["filters"]["equipment_filters"]["filters"]["spirit"],
            json!({"min":120.,"max":150.})
        );
        assert_eq!(tuned["stats"][0]["filters"], json!([]));
        opts.preset(&mut item, Some(Pricing::Quick));
        assert!(search(&item, &opts)["filters"]["equipment_filters"].is_null());
        opts.toggle_base(&item);
        opts.set_rarity(&mut item, "Rare");
        opts.preset(&mut item, Some(Pricing::Craft));
        assert_eq!(search(&item, &opts), q);
    }

    #[test]
    fn localized_sceptre_and_spirit_mod_are_independent() {
        let mut parser = Parser::default();
        let item = parser.parse("Редкость: Волшебный\nГремящий скипетр\n--------\nДух: 147\nГнезда: S S\nУровень предмета: 82\nДарует умение: Приспешник скелет-воин 18 уровня").unwrap();
        let q = search(&item, &Filters::default());
        assert_eq!(q["type"], "Rattling Sceptre");
        assert_eq!(
            q["filters"]["equipment_filters"]["filters"]["spirit"]["min"],
            147.
        );
        assert_eq!(
            q["stats"][0]["filters"][0]["id"],
            "skill.summon_skeleton_warrior"
        );
        let amulet = parser
            .parse("Rarity: Magic\nGold Amulet\n--------\nItem Level: 82\n--------\n+37 to Spirit")
            .unwrap();
        assert!(amulet.details.iter().all(|s| s.id != crate::item::SPIRIT));
        let corrupted = parser
            .parse(&format!(
                "{}\nCorrupted",
                include_str!("../examples/chronal-sceptre.txt")
            ))
            .unwrap();
        assert_eq!(corrupted.pricing, Pricing::Quick);
        assert!(corrupted.details.iter().all(|s| !s.selected));
    }

    #[test]
    fn greatsword_prefers_the_craftable_base_and_fixed_mod() {
        use crate::item::{EMPTY_PREFIX, EMPTY_SUFFIX};
        let mut item = Parser::default()
            .parse(include_str!("../examples/greatsword.txt"))
            .unwrap();
        assert_eq!(item.heading(), "Greatsword");
        assert_eq!(item.title, "Ghoul Beak");
        assert_eq!(item.category.as_deref(), Some("weapon.twosword"));
        assert_eq!(item.pricing, Pricing::Craft);
        assert!(item.unmatched.is_empty());
        let mut opts = Filters::default();
        let q = search(&item, &opts);
        assert_eq!(q["type"], "Greatsword");
        assert!(q["name"].is_null());
        assert_eq!(
            q["filters"]["type_filters"]["filters"],
            json!({"rarity":{"option":"rare"},"ilvl":{"min":81.}})
        );
        assert_eq!(
            q["filters"]["misc_filters"]["filters"],
            json!({
                "corrupted":{"option":"false"}, "mirrored":{"option":"false"}, "sanctified":{"option":"false"}
            })
        );
        assert_eq!(
            q["stats"][0]["filters"],
            json!([{"id":"fractured.stat_9187492","value":{"min":5.},"disabled":false}])
        );
        assert!(q["filters"]["equipment_filters"].is_null());
        for s in &mut item.details {
            s.selected = true;
        }
        item.stats[2].selected = true;
        item.stats[2].max = Some(40.);
        let full = search(&item, &opts);
        assert_eq!(
            full["filters"]["equipment_filters"]["filters"],
            json!({
                "dps":{"min":162.5}, "pdps":{"min":162.5}, "crit":{"min":7.5}, "aps":{"min":1.}
            })
        );
        let stats = &full["stats"][0]["filters"];
        assert_eq!(stats[1]["id"], "explicit.stat_3639275092");
        assert_eq!(stats[1]["value"], json!({"min":-40., "max":-35.}));
        assert_eq!(stats[2]["id"], EMPTY_PREFIX);
        assert_eq!(stats[2]["value"]["min"], 3.);
        assert_eq!(stats[3]["id"], EMPTY_SUFFIX);
        assert_eq!(stats[3]["value"]["min"], 1.);
        opts.any_corruption = true;
        assert!(search(&item, &opts)["filters"]["misc_filters"].is_null());
        opts.preset(&mut item, Some(Pricing::Quick));
        let quick = search(&item, &opts);
        assert_eq!(
            quick["stats"][0]["filters"][0]["id"],
            "explicit.stat_9187492"
        );
        assert!(quick["filters"]["type_filters"]["filters"]["ilvl"].is_null());
        opts.preset(&mut item, None);
        assert_eq!(search(&item, &opts), q);
    }

    #[test]
    fn gloves_use_global_attack_speed_and_independent_fracture_filters() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/vaal-mitts.txt"))
            .unwrap();
        assert_eq!(item.pricing, Pricing::Quick);
        assert_eq!(item.heading(), "Vaal Mitts");
        let opts = Filters::default();
        assert_eq!(item.stats[3].id, "fractured.stat_681332047");
        let q = search(&item, &opts);
        let rows = &q["stats"][0]["filters"];
        assert_eq!(rows[0]["id"], "explicit.stat_3299347043");
        assert_eq!(rows[1]["id"], "explicit.stat_3032590688");
        assert_eq!(rows[2]["id"], "explicit.stat_681332047");
        item.stats[0].exact_source = true;
        item.stats[0].min = Some(88.);
        item.stats[0].max = Some(99.);
        let mixed = search(&item, &opts);
        let rows = &mixed["stats"][0]["filters"];
        assert_eq!(rows[0]["id"], "fractured.stat_3299347043");
        assert_eq!(rows[0]["value"], json!({"min":88., "max":99.}));
        assert_eq!(rows[2]["id"], "explicit.stat_681332047");
        let url = link("Standard", &mixed);
        let encoded = URL_SAFE_NO_PAD
            .decode(url.rsplit('/').next().unwrap())
            .unwrap();
        let decoded: Value =
            serde_json::from_reader(flate2::read::GzDecoder::new(&encoded[..])).unwrap();
        assert_eq!(decoded, mixed);
        item.select_best();
        assert_eq!(search(&item, &opts), q);
    }

    #[test]
    fn quick_price_ignores_special_sources_and_strict_filters_keep_their_bounds() {
        let mut item = Parser::default()
            .parse(
                "Rarity: Rare\nVaal Mitts\n--------\nItem Level: 81\n--------\n\
             +145 to maximum Life (crafted)\n+34% to Lightning Resistance (fractured)\n\
             18% increased Rarity of Items found (desecrated)\n+22 to Dexterity",
            )
            .unwrap();
        let opts = Filters::default();
        assert_eq!(item.pricing, Pricing::Quick);
        let initial = search(&item, &opts);
        assert_eq!(
            initial["stats"][0]["filters"],
            json!([
                {"id":"explicit.stat_3299347043","value":{"min":145.},"disabled":false},
                {"id":"explicit.stat_1671376347","value":{"min":34.},"disabled":false},
                {"id":"explicit.stat_3917489142","value":{"min":18.},"disabled":false}
            ])
        );
        item.stats[2].min = Some(15.);
        item.stats[2].max = Some(18.);
        item.stats[2].exact_source = true;
        let strict = search(&item, &opts);
        let mut expected = initial.clone();
        expected["stats"][0]["filters"][2] = json!({
            "id":"desecrated.stat_3917489142","value":{"min":15.,"max":18.},"disabled":false
        });
        assert_eq!(strict, expected);
        item.select_mode(Pricing::Craft);
        assert_eq!(
            search(&item, &opts)["stats"][0]["filters"],
            json!([
                {"id":"fractured.stat_1671376347","value":{"min":34.},"disabled":false}
            ])
        );
        item.select_mode(Pricing::Quick);
        assert_eq!(search(&item, &opts), initial);
    }

    #[test]
    fn ordinary_life_search_combines_fractured_and_regular_contributions() {
        let mut item = Parser::default()
            .parse(
                "Rarity: Rare\nVictory Touch\nVaal Mitts\n--------\n\
             { Fractured Prefix Modifier (Tier: 3) }\n+31 to maximum Life\n\
             { Prefix Modifier (Tier: 1) }\n+144 to maximum Life",
            )
            .unwrap();
        let opts = Filters::default();
        let q = search(&item, &opts);
        assert_eq!(
            q["stats"][0]["filters"],
            json!([
                {"id":"explicit.stat_3299347043","value":{"min":175.},"disabled":false}
            ])
        );
        item.stats[0].exact_source = true;
        let q = search(&item, &opts);
        assert_eq!(
            q["stats"][0]["filters"],
            json!([
                {"id":"fractured.stat_3299347043","value":{"min":31.},"disabled":false},
                {"id":"explicit.stat_3299347043","value":{"min":144.},"disabled":false}
            ])
        );
    }

    #[test]
    fn match_corruption_unless_removed_and_skip_currency() {
        let mut parser = Parser::default();
        for text in [
            "Rarity: Rare\nGreatsword\n--------\nCorrupted",
            "Rarity: Gem\nFireball\n--------\nTwice Corrupted",
            "Редкость: Редкий\nПерчатки\n--------\nОсквернено",
            "Редкость: Редкий\nПерчатки\n--------\nДважды осквернено",
        ] {
            let item = parser.parse(text).unwrap();
            assert!(item.corrupted && !item.can_craft());
            let mut opts = Filters::default();
            assert_eq!(
                search(&item, &opts)["filters"]["misc_filters"]["filters"]["corrupted"]["option"],
                "true"
            );
            opts.any_corruption = true;
            assert!(
                search(&item, &opts)["filters"]["misc_filters"]["filters"]["corrupted"].is_null()
            );
        }
        let currency = parser
            .parse("Rarity: Currency\nDivine Orb\n--------\n")
            .unwrap();
        assert!(search(&currency, &Filters::default())["filters"]["misc_filters"].is_null());
    }

    #[test]
    fn rite_of_passage_prices_the_rolled_spirit_and_duration() {
        let mut parser = Parser::default();
        let mut opts = Filters::default();
        let text = include_str!("../examples/rite-of-passage.txt");
        let mut item = parser.parse(text).unwrap();
        assert_eq!(item.stats.len(), 2);
        assert_eq!(item.stats[0].id, "implicit.stat_4010341289");
        let q = search(&item, &opts);
        assert_eq!(q["name"], "Rite of Passage");
        assert_eq!(q["type"], "Golden Charm");
        assert_eq!(
            q["filters"]["type_filters"]["filters"],
            json!({"rarity":{"option":"unique"}})
        );
        assert_eq!(
            q["filters"]["misc_filters"]["filters"]["corrupted"]["option"],
            "false"
        );
        assert_eq!(
            q["stats"][0]["filters"],
            json!([
                {"id":"explicit.stat_2839557359","value":{"min":18.},"disabled":false}
            ])
        );
        item.stats[0].selected = true;
        item.relax_selected();
        let relaxed = search(&item, &opts);
        assert_eq!(relaxed["stats"][0]["filters"][1]["value"]["min"], 16.);
        opts.preset(&mut item, None);
        assert_eq!(search(&item, &opts), q);

        let other = text.replace("Cat for 18", "Owl for 14(10-20)");
        let owl = parser.parse(&other).unwrap();
        assert_eq!(
            search(&owl, &opts)["stats"][0]["filters"],
            json!([
                {"id":"explicit.stat_300107724","value":{"min":14.},"disabled":false}
            ])
        );
        let ru = parser
            .parse(
                "Редкость: Уникальный\nОбряд инициации\nЗолотой оберег\n--------\n\
            15% повышение редкости найденных предметов\n--------\n\
            Наделяет одержимостью духа кошки на 18 секунд(-ы) при использовании",
            )
            .unwrap();
        assert_eq!(search(&ru, &opts), q);
    }

    #[test]
    fn massive_mitts_quick_price_compares_gloves_with_identical_thresholds() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/massive-mitts.txt"))
            .unwrap();
        let mut opts = Filters::default();
        assert_eq!(item.pricing, Pricing::Quick);
        assert_eq!(item.heading(), "Massive Mitts");
        let initial = search(&item, &opts);
        assert!(initial.get("type").is_none());
        assert_eq!(
            initial["filters"]["type_filters"]["filters"],
            json!({
                "category":{"option":"armour.gloves"},"rarity":{"option":"rare"}
            })
        );
        item.select_total(crate::item::TOTAL_RES, true);
        let wide = search(&item, &opts);
        assert!(wide.get("type").is_none());
        assert_eq!(wide["filters"], initial["filters"]);
        assert_eq!(
            wide["filters"]["misc_filters"]["filters"]["corrupted"]["option"],
            "false"
        );
        assert_eq!(
            wide["stats"][0]["filters"],
            json!([
                {"id":"explicit.stat_1754445556","value":{"min":19.5},"disabled":false},
                {"id":"explicit.stat_1573130764","value":{"min":34.5},"disabled":false},
                {"id":"explicit.stat_3032590688","value":{"min":7.5},"disabled":false},
                {"id":crate::item::TOTAL_RES,"value":{"min":69.},"disabled":false}
            ])
        );
        opts.toggle_base(&item);
        let exact = search(&item, &opts);
        assert_eq!(exact["type"], "Massive Mitts");
        assert!(
            exact["filters"]["type_filters"]["filters"]
                .get("category")
                .is_none()
        );
        assert_eq!(exact["stats"], wide["stats"]);
        opts.toggle_base(&item);
        assert_eq!(search(&item, &opts), wide);
        opts.preset(&mut item, Some(Pricing::Craft));
        assert_eq!(search(&item, &opts)["type"], "Massive Mitts");
        opts.preset(&mut item, Some(Pricing::Quick));
        assert!(opts.whole_class(&item));
        opts.toggle_base(&item);
        opts.preset(&mut item, None);
        assert!(opts.whole_class(&item));
    }

    #[test]
    fn quick_price_uses_the_rare_equipment_class_even_without_modifiers() {
        let mut parser = Parser::default();
        let opts = Filters::default();
        let gloves = parser
            .parse("Rarity: Rare\nMassive Mitts\n--------\nUnidentified")
            .unwrap();
        let q = search(&gloves, &opts);
        assert!(q.get("type").is_none());
        assert_eq!(
            q["filters"]["type_filters"]["filters"],
            json!({
                "category":{"option":"armour.gloves"},"rarity":{"option":"rare"}
            })
        );
        let unknown = parser
            .parse("Rarity: Rare\nUnknown Base\n--------\n+145 to maximum Life")
            .unwrap();
        assert_eq!(search(&unknown, &opts)["type"], "Unknown Base");
    }

    #[test]
    fn switching_rarity_and_base_keeps_level_and_listing_filters() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/talons.txt"))
            .unwrap();
        let mut opts = Filters::default();
        opts.toggle_base(&item);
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
        opts.toggle_base(&item);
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
        opts = Filters::default();
        item.select_best();
        opts.toggle_base(&item);
        assert_eq!(search(&item, &opts), original);
    }

    #[test]
    fn attribute_total_has_its_own_range_link_and_relaxation() {
        use crate::item::{ILVL, TOTAL_ATTRIBUTES};
        let mut item = Parser::default()
            .parse("Rarity: Rare\nVaal Mitts\n--------\nItem Level: 81\n--------\n+12 to Dexterity\n+10 to Strength")
            .unwrap();
        let opts = Filters::default();
        let original = search(&item, &opts);
        assert_eq!(original["stats"][0]["filters"].as_array().unwrap().len(), 2);
        item.select_total(TOTAL_ATTRIBUTES, true);
        assert!(item.selected_modifiers().is_empty());
        for detail in &mut item.details {
            match detail.id.as_str() {
                ILVL => detail.selected = true,
                TOTAL_ATTRIBUTES => detail.max = Some(30.),
                _ => {}
            }
        }
        let query = search(&item, &opts);
        assert_eq!(
            query["stats"][0]["filters"],
            json!([
                {"id":"pseudo.pseudo_total_attributes","value":{"min":22., "max":30.},"disabled":false}
            ])
        );
        let url = link("Standard", &query);
        let encoded = URL_SAFE_NO_PAD
            .decode(url.rsplit('/').next().unwrap())
            .unwrap();
        let decoded: Value =
            serde_json::from_reader(flate2::read::GzDecoder::new(&encoded[..])).unwrap();
        assert_eq!(decoded, query);
        assert!(item.can_relax());
        item.relax_selected();
        let relaxed = search(&item, &opts);
        assert_eq!(
            relaxed["stats"][0]["filters"][0]["value"],
            json!({"min":19.,"max":30.})
        );
        assert_eq!(
            relaxed["filters"]["type_filters"]["filters"]["ilvl"]["min"],
            81.
        );
        item.select_best();
        assert_eq!(search(&item, &opts), original);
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
        item.select_total(TOTAL_RES, true);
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
    fn bulk_currency_preserves_stock_and_uses_a_different_payment_currency() {
        let mut parser = Parser::default();
        let mut opts = Filters::default();
        for text in [
            include_str!("../examples/potent-liquid-ferocity.txt"),
            "Редкость: Валюта\nГустая жидкая свирепость\n--------\n",
        ] {
            let item = parser.parse(text).unwrap();
            assert!(item.stats.is_empty() && item.unmatched.is_empty());
            assert_eq!(item.scout, Some(13881));
            let default = search(&item, &opts);
            assert_eq!(
                default,
                json!({"status":{"option":"online"},"have":["exalted","divine"],"want":["potent-liquid-ferocity"],"minimum":1})
            );
            opts.min_stock = 3;
            let q = query(&item, &opts, Currency::Divine, TradeMode::InstantBuyout);
            assert_eq!(q["minimum"], 3);
            assert_eq!(q["have"], json!(["divine"]));
            let url = link("Test League", &q);
            assert!(
                url.starts_with("https://pathofexile2.com/trade/exchange/poe2/Test%20League/H4sI")
            );
            let encoded = URL_SAFE_NO_PAD
                .decode(url.rsplit('/').next().unwrap())
                .unwrap();
            let decoded: Value =
                serde_json::from_reader(flate2::read::GzDecoder::new(&encoded[..])).unwrap();
            assert_eq!(decoded, q);
            opts.regular_search = true;
            let regular = search(&item, &opts);
            assert_eq!(regular["type"], "Potent Liquid Ferocity");
            assert_eq!(regular["status"]["option"], "securable");
            opts = Filters::default();
        }
        let divine = parser
            .parse("Rarity: Currency\nDivine Orb\n--------\n")
            .unwrap();
        assert_eq!(search(&divine, &opts)["have"], json!(["exalted"]));
        assert_eq!(payment("exalted", Currency::Exalted), Currency::Divine);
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
        let mut exact = Filters::default();
        exact.toggle_base(&item);
        let url = link(
            "Test League",
            &query(&item, &exact, Currency::Divine, TradeMode::InPerson),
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
            &Filters::default(),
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
