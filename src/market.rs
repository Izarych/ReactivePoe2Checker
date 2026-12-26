//! Offline comparisons within one league and equipment category.
use crate::item::{Item, total_contribution};
use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

mod ratings;
pub mod updates;

const TABLES: [&str; 2] = ["feature_importances_index", "craft_oracle_affix_catalog"];

#[derive(Deserialize, Serialize)]
struct Index {
    league: String,
    date: String,
    trained_at: DateTime<Utc>,
    pack: String,
    tables: [String; 2],
    bases: HashMap<String, String>,
    #[serde(default)]
    divine_rates: HashMap<String, f64>,
}

#[derive(Deserialize, Serialize)]
struct Row(f64, Vec<(u16, f64)>);
#[derive(Deserialize, Serialize)]
struct Samples(HashMap<String, u16>, Vec<Row>);

enum SampleField {
    Modifier(u16),
    Total(HashMap<u16, u8>),
}

impl SampleField {
    fn value(&self, row: &[(u16, f64)]) -> Option<f64> {
        match self {
            Self::Modifier(id) => row.iter().find(|(i, _)| i == id).map(|(_, v)| *v),
            Self::Total(columns) => row
                .iter()
                .filter_map(|(id, v)| columns.get(id).map(|count| v * f64::from(*count)))
                .reduce(|a, b| a + b),
        }
    }
}

pub struct Market {
    root: PathBuf,
    path: PathBuf,
    index: Option<Index>,
    loaded: Option<(String, Samples)>,
    guide: Option<ratings::Guide>,
}

pub struct Estimate {
    pub median: f64,
    pub divine_rate: Option<f64>,
    pub prices: Vec<f64>,
    pub date: String,
    pub approximate: bool,
}

fn read_index(path: &Path) -> Option<Index> {
    let data = fs::read(path.join("index.json")).ok()?;
    serde_json::from_slice(&data).ok()
}

fn decompress(path: &Path, name: &str) -> io::Result<Vec<u8>> {
    let file = fs::File::open(path.join(format!("{name}.gz")))?;
    let mut raw = Vec::new();
    GzDecoder::new(file).take(32 << 20).read_to_end(&mut raw)?;
    Ok(raw)
}

impl Market {
    pub fn new() -> Self {
        let folder = std::env::current_exe()
            .unwrap_or_default()
            .with_file_name("market");
        let path = if folder.is_dir() {
            folder
        } else {
            PathBuf::from("market")
        };
        Self {
            index: read_index(&path),
            root: path.clone(),
            path,
            loaded: None,
            guide: None,
        }
    }

    pub fn watch(&self, league: &str, ctx: eframe::egui::Context) -> updates::Watcher {
        updates::Watcher::start(self.root.clone(), league.to_owned(), ctx)
    }

    pub fn select(&mut self, league: &str) {
        let (path, index) = updates::current(&self.root, league);
        self.path = path;
        self.index = index;
        self.loaded = None;
        self.guide = None;
    }

    pub fn league(&self) -> Option<&str> {
        self.index.as_ref().map(|idx| idx.league.as_str())
    }

    pub fn date(&self, league: &str) -> Option<&str> {
        self.index
            .as_ref()
            .filter(|i| i.league == league)
            .map(|i| i.date.as_str())
    }

    fn load(&mut self, league: &str, item: &Item) -> Result<(), &'static str> {
        if item.rarity != "Rare" {
            return Err("Для этой базы доступен поиск на Trade");
        }
        let index = self
            .index
            .as_ref()
            .ok_or("Локальная выборка не установлена")?;
        if index.league != league {
            return Err("Для этой лиги нет локальной выборки");
        }
        let category = match item.stats.iter().find(|s| s.id == "map_filters.map_tier") {
            Some(tier) => format!("waystone_t{}", tier.min.unwrap_or_default()),
            None => index
                .bases
                .get(&item.base)
                .cloned()
                .ok_or("Нет выборки для этой базы")?,
        };
        if !category
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("Неизвестная категория");
        }
        if self.loaded.as_ref().is_none_or(|(key, _)| key != &category) {
            let raw = decompress(&self.path, &category).map_err(|_| "Ошибка чтения выборки")?;
            let samples = serde_json::from_slice(&raw).map_err(|_| "Неверный формат выборки")?;
            self.loaded = Some((category, samples));
        }
        Ok(())
    }

    pub fn rate(&mut self, league: &str, item: &mut Item) {
        for stat in &mut item.stats {
            stat.rating = None;
        }
        if self.load(league, item).is_err() {
            return;
        }
        let guide = self
            .guide
            .get_or_insert_with(|| ratings::Guide::load(&self.path).unwrap_or_default());
        if let Some((category, samples)) = &self.loaded {
            guide.rate(category, samples, item);
        }
    }

    pub fn estimate(&mut self, league: &str, item: &Item) -> Result<Estimate, &'static str> {
        self.load(league, item)?;
        let (category, samples) = self.loaded.as_ref().unwrap();
        let index = self.index.as_ref().unwrap();
        let mut estimate = samples.compare(item, &index.date)?;
        estimate.divine_rate = index.divine_rates.get(category).copied();
        Ok(estimate)
    }
}

impl Samples {
    fn compare(&self, item: &Item, date: &str) -> Result<Estimate, &'static str> {
        let mut filters = Vec::new();
        let mut missing = item.details.iter().any(|s| s.selected && !s.is_total());
        let mut original = true;
        for stat in item.selected_modifiers() {
            if stat.id == "map_filters.map_tier" {
                continue;
            }
            original &= stat.min == stat.value && stat.max.is_none();
            if let Some(id) = self.0.get(stat.id) {
                filters.push((
                    SampleField::Modifier(*id),
                    stat.min,
                    stat.max,
                    stat.value.unwrap_or(1.0),
                ));
            } else {
                missing = true;
            }
        }
        for total in item.details.iter().filter(|s| s.selected && s.is_total()) {
            // Multiple Trade domains can point to the same StashSage column.
            let columns: HashMap<_, _> = self
                .0
                .iter()
                .filter_map(|(id, &column)| {
                    let (group, count) = total_contribution(id)?;
                    (group == total.id).then_some((column, count))
                })
                .collect();
            if columns.is_empty() {
                return Err("Один из фильтров доступен только на Trade");
            }
            original &= total.min == total.value && total.max.is_none();
            filters.push((
                SampleField::Total(columns),
                total.min,
                total.max,
                total.value.unwrap_or(1.),
            ));
        }
        if filters.is_empty() {
            return Err("Отметьте статы для оценки");
        }
        // Only approximate the initial estimate. Trade and edited minima stay exact.
        let can_approximate = original && filters.len() >= 2;
        if missing && !can_approximate {
            return Err("Один из фильтров доступен только на Trade");
        }

        let mut matches = Vec::new();
        let mut nearby = Vec::new();
        let mut wider = Vec::new();
        'sample: for Row(price, row) in &self.1 {
            let mut distance = 0.0;
            let mut worst = 0.0_f64;
            let mut shortfall = 0.0;
            for &(ref field, min, max, target) in &filters {
                let Some(value) = field.value(row) else {
                    continue 'sample;
                };
                if max.is_some_and(|max| value > max) {
                    continue 'sample;
                }
                if let Some(min) = min
                    && value < min
                {
                    if !can_approximate || min == 0.0 {
                        continue 'sample;
                    }
                    let deficit = (min - value) / min.abs();
                    worst = worst.max(deficit);
                    shortfall += deficit;
                    if worst > 0.25 || shortfall > 0.1 * filters.len() as f64 {
                        continue 'sample;
                    }
                }
                distance += ((value - target) / target.abs().max(1.0)).powi(2);
            }
            if worst == 0.0 {
                matches.push((distance, *price));
            } else if worst <= 0.1 {
                nearby.push((distance, *price));
            } else if !missing && filters.len() >= 3 {
                // Sparse combinations: keep every mod and limit the mean
                // shortfall to 10%. Better rolls cannot offset a missing one.
                wider.push((distance, *price));
            }
        }
        let approximate = missing || matches.len() < 3;
        if matches.len() < 3 {
            matches.extend(nearby);
        }
        if matches.len() < 3 {
            matches.extend(wider);
        }
        if matches.len() < 3 {
            return Err("Мало совпадений. Снизьте минимум или снимите фильтр.");
        }
        // Include ties at the cutoff: source rows can be ordered by price.
        matches.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut cutoff = matches[matches.len().min(20) - 1].0;
        // Avoid padding a good group with substantially stronger rolls just to
        // reach twenty items. Distances are sums of squared relative deviations.
        let close = filters.len() as f64 * 0.20_f64.powi(2);
        if matches.len() >= 5 && matches[4].0 <= close {
            cutoff = cutoff.min(close);
        }
        let mut prices: Vec<_> = matches
            .into_iter()
            .take_while(|(d, _)| *d <= cutoff)
            .map(|(_, p)| p)
            .collect();
        prices.sort_unstable_by(f64::total_cmp);
        let mid = prices.len() / 2;
        let median = (prices[mid] + prices[(prices.len() - 1) / 2]) / 2.0;
        Ok(Estimate {
            median,
            divine_rate: None,
            prices,
            date: date.into(),
            approximate,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{Parser, TOTAL_ATTRIBUTES, TOTAL_RES};

    #[test]
    fn attribute_estimate_counts_each_column_once_and_accepts_mixed_rolls() {
        let mut item = Parser::default()
            .parse("Rarity: Rare\nGold Ring\n--------\n+22 to Dexterity")
            .unwrap();
        item.select_total(TOTAL_ATTRIBUTES, true);
        item.details
            .iter_mut()
            .find(|s| s.id == TOTAL_ATTRIBUTES)
            .unwrap()
            .max = Some(24.);
        let samples = Samples(
            HashMap::from([
                ("explicit.stat_3261801346".into(), 1),
                ("fractured.stat_3261801346".into(), 1),
                ("explicit.stat_4080418644".into(), 2),
                ("explicit.stat_1379411836".into(), 3),
                ("explicit.stat_2897413282".into(), 3),
                ("explicit.stat_538848803".into(), 4),
            ]),
            vec![
                Row(10., vec![(1, 22.)]),
                Row(11., vec![(1, 10.), (2, 12.)]),
                Row(12., vec![(3, 8.)]),
                Row(13., vec![(4, 11.)]),
                Row(1., vec![(1, 11.)]),
                Row(1., vec![(3, 4.)]),
                Row(1., vec![(2, 25.)]),
                Row(1., vec![(5, 23.)]),
            ],
        );
        assert_eq!(
            samples.compare(&item, "").unwrap().prices,
            [10., 11., 12., 13.]
        );
    }

    #[test]
    fn both_totals_accept_other_elements_but_exclude_chaos() {
        let mut item = Parser::default()
            .parse(
                "Rarity: Rare\nGold Ring\n--------\n+22 to Dexterity\n+34% to Lightning Resistance",
            )
            .unwrap();
        item.select_total(TOTAL_ATTRIBUTES, true);
        item.select_total(TOTAL_RES, true);
        let samples = Samples(
            HashMap::from([
                ("explicit.stat_4080418644".into(), 1),
                ("explicit.stat_3372524247".into(), 2),
                ("explicit.stat_4220027924".into(), 3),
                ("explicit.stat_2901986750".into(), 4),
                ("explicit.stat_2923486259".into(), 5),
            ]),
            vec![
                Row(10., vec![(1, 22.), (2, 34.)]),
                Row(11., vec![(1, 22.), (2, 10.), (3, 24.)]),
                Row(12., vec![(1, 22.), (4, 12.)]),
                Row(1., vec![(1, 22.), (5, 50.)]),
                Row(1., vec![(2, 50.)]),
            ],
        );
        assert_eq!(samples.compare(&item, "").unwrap().prices, [10., 11., 12.]);
    }

    #[test]
    fn comparable_rolls_are_not_diluted_by_expensive_outliers() {
        let item = Parser::default()
            .parse("Rarity: Rare\nGold Ring\n--------\n+80 to maximum Life")
            .unwrap();
        let mut samples = Samples(
            HashMap::from([(item.stats[0].id.clone(), 1)]),
            (0..5)
                .map(|i| Row(10. + i as f64, vec![(1, 80. + i as f64)]))
                .collect(),
        );
        samples
            .1
            .extend((0..15).map(|_| Row(1000., vec![(1, 130.)])));
        let q = samples.compare(&item, "").unwrap();
        assert_eq!(q.prices.len(), 5);
        assert_eq!(q.median, 12.);
    }

    #[test]
    #[ignore = "requires the bundled StashSage tables"]
    fn hybrid_gloves_snapshot() {
        let mut market = Market::new();
        let league = market.league().unwrap().to_string();
        let mut item = Parser::default()
            .parse(include_str!("../examples/talons.txt"))
            .unwrap();
        market.rate(&league, &mut item);
        item.select_best();
        let q = market.estimate(&league, &item).unwrap();
        let rate = q.divine_rate.unwrap();
        println!(
            "{}: {} observations, {} ex, {} ex/div",
            q.date,
            q.prices.len(),
            q.median,
            rate
        );
        assert!((q.median / rate - 1.).abs() < 0.005);
    }

    #[test]
    fn nearby_comparisons_leave_search_values_untouched() {
        let mut item = Parser::default()
            .parse(
                "Rarity: Rare\nGold Ring\n--------\n+100 to maximum Life\n+40% to Cold Resistance",
            )
            .unwrap();
        let samples = Samples(
            HashMap::from([(item.stats[0].id.clone(), 1), (item.stats[1].id.clone(), 2)]),
            vec![
                Row(12., vec![(1, 100.), (2, 40.)]),
                Row(7., vec![(1, 90.), (2, 39.)]),
                Row(9., vec![(1, 98.), (2, 36.)]),
                Row(1., vec![(1, 89.), (2, 40.)]),
            ],
        );
        let estimate = samples.compare(&item, "").unwrap();
        assert!(estimate.approximate);
        assert_eq!(estimate.median, 9.);
        assert_eq!(item.stats[0].min, Some(100.));
        item.stats[0].min = Some(99.);
        assert!(samples.compare(&item, "").is_err());
    }

    #[test]
    fn sparse_triples_require_all_mods_and_limit_shortfalls() {
        let item = Parser::default()
            .parse("Rarity: Rare\nGold Ring\n--------\n+100 to maximum Life\n+40% to Cold Resistance\n+40% to Fire Resistance")
            .unwrap();
        let samples = Samples(
            item.stats
                .iter()
                .enumerate()
                .map(|(i, s)| (s.id.clone(), i as u16))
                .collect(),
            vec![
                Row(15., vec![(0, 100.), (1, 40.), (2, 40.)]),
                Row(9., vec![(0, 95.), (1, 39.), (2, 39.)]),
                Row(6., vec![(0, 100.), (1, 30.), (2, 40.)]),
                Row(1., vec![(0, 150.), (1, 29.), (2, 40.)]),
                Row(1., vec![(0, 85.), (1, 34.), (2, 39.)]),
                Row(1., vec![(0, 100.), (1, 40.)]),
            ],
        );
        let estimate = samples.compare(&item, "").unwrap();
        assert!(estimate.approximate);
        assert_eq!(estimate.prices, [6., 9., 15.]);
    }

    #[test]
    fn estimate_uses_selected_stats_and_keeps_ties() {
        let mut item = Parser::default()
            .parse("Rarity: Rare\nGold Ring\n--------\n+80 to maximum Life")
            .unwrap();
        let samples = Samples(
            HashMap::from([(item.stats[0].id.clone(), 1)]),
            (1..=24).map(|p| Row(p as f64, vec![(1, 80.)])).collect(),
        );
        let q = samples.compare(&item, "2026-12-25").unwrap();
        assert_eq!(q.median, 12.5);
        assert_eq!(q.prices.len(), 24);
        item.stats[0].min = Some(81.);
        assert!(samples.compare(&item, "").is_err());
        item.stats[0].selected = false;
        assert!(samples.compare(&item, "").is_err());
    }

    #[test]
    #[ignore = "requires the bundled StashSage tables"]
    fn modifier_snapshot() {
        use crate::item::Badge;
        let mut market = Market::new();
        let league = market.league().unwrap().to_string();
        let mut parser = Parser::default();
        let mut gloves = parser
            .parse(
                "Rarity: Rare\nCorpse Grip\nBurnished Gauntlets\n--------\n\
            { Prefix Modifier (Tier: 2) }\nAdds 20(16-20) to 29(25-31) Cold damage to Attacks\n\
            { Desecrated Prefix Modifier (Tier: 1) }\n+157(140-159) to maximum Life\n\
            { Prefix Modifier (Tier: 3) }\nAdds 11(7-11) to 18(14-20) Physical Damage to Attacks\n\
            { Suffix Modifier (Tier: 4) }\n+29(26-30)% to Cold Resistance\n\
            { Suffix Modifier (Tier: 2) }\n+34(32-37)% of Armour also applies to Elemental Damage\n\
            { Suffix Modifier (Tier: 1) }\n+2 to Level of all Melee Skills",
            )
            .unwrap();
        let start = std::time::Instant::now();
        market.rate(&league, &mut gloves);
        println!("First rating: {:?}", start.elapsed());
        gloves.select_best();
        let badges: Vec<_> = gloves
            .stats
            .iter()
            .map(|s| s.rating.map(|r| r.badge).unwrap_or_default())
            .collect();
        assert_eq!(
            badges,
            [
                Badge::None,
                Badge::Star,
                Badge::None,
                Badge::None,
                Badge::None,
                Badge::Diamond
            ]
        );
        assert_eq!(gloves.stats[5].rating.unwrap().rank, 1);
        assert!(gloves.stats[1].selected && gloves.stats[5].selected);
        assert_eq!(gloves.stats.iter().filter(|s| s.selected).count(), 3);
        for s in gloves.stats.iter().filter(|s| s.selected) {
            println!("Auto: {}", s.label);
        }
        let start = std::time::Instant::now();
        gloves.relax_selected();
        market.rate(&league, &mut gloves);
        println!("Repeated rating: {:?}", start.elapsed());
        assert_eq!(gloves.stats[5].min, Some(1.));
        assert_eq!(gloves.stats[5].rating.unwrap().badge, Badge::Diamond);
        gloves.select_best();
        assert_eq!(gloves.stats[5].min, Some(2.));
        market.rate("Standard", &mut gloves);
        assert!(gloves.stats.iter().all(|s| s.rating.is_none()));
        assert_eq!(gloves.stats[5].tier, Some(1));
        let mut boots = parser.parse("Rarity: Rare\nFortress Sabatons\n--------\n{ Prefix Modifier (Tier: 2) }\n30% increased Movement Speed").unwrap();
        market.rate(&league, &mut boots);
        assert_eq!(boots.stats[0].rating.unwrap().badge, Badge::Star);
        let mut top = parser
            .parse("Rarity: Rare\nFortress Sabatons\n--------\n35% increased Movement Speed")
            .unwrap();
        market.rate(&league, &mut top);
        assert_eq!(top.stats[0].rating.unwrap().badge, Badge::Diamond);
        assert_eq!(top.stats[0].tier, None);
        let mut ru = parser.parse("Редкость: Редкий\nПолированные перчатки\n--------\n{ Суффикс (Уровень: 1) }\n+2 к уровню всех камней умений ближнего боя").unwrap();
        market.rate(&league, &mut ru);
        assert_eq!(ru.stats[0].tier, Some(1));
        assert_eq!(ru.stats[0].rating.unwrap().badge, Badge::Diamond);
    }

    #[test]
    #[ignore = "requires the optional offline market snapshot"]
    fn ring_snapshot() {
        let mut market = Market::new();
        let item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        let league = market.league().unwrap().to_string();
        let q = market.estimate(&league, &item).unwrap();
        println!(
            "{}: {} observations, median {} ex",
            q.date,
            q.prices.len(),
            q.median
        );
        assert!(q.median > 0.0);
        assert!(market.estimate("Standard", &item).is_err());
        let ring = Parser::default()
            .parse(
                "Rarity: Rare\nTest\nGold Ring\n--------\n\
            { Fractured Prefix Modifier }\nAdds 29(25-29) to 37(37-45) Fire damage to Attacks\n\
            { Prefix Modifier }\n+119(100-119) to maximum Life\n\
            { Prefix Modifier }\nAdds 24(21-24) to 37(32-37) Cold damage to Attacks",
            )
            .unwrap();
        assert!(market.estimate(&league, &ring).unwrap().median > 0.);
    }
}
