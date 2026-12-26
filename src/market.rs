//! Offline comparisons within one league and equipment category.
use crate::item::Item;
use flate2::read::GzDecoder;
use serde::Deserialize;
use std::{collections::HashMap, fs, io::Read, path::PathBuf};

#[derive(Deserialize)]
struct Index {
    league: String,
    date: String,
    bases: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Row(f64, Vec<(u16, f64)>);
#[derive(Deserialize)]
struct Samples(HashMap<String, u16>, Vec<Row>);

pub struct Market {
    path: PathBuf,
    index: Option<Index>,
    loaded: Option<(String, Samples)>,
}

pub struct Estimate {
    pub median: f64,
    pub prices: Vec<f64>,
    pub date: String,
    pub approximate: bool,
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
        let index = fs::read(path.join("index.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        Self {
            path,
            index,
            loaded: None,
        }
    }

    pub fn league(&self) -> Option<&str> {
        self.index.as_ref().map(|idx| idx.league.as_str())
    }

    pub fn estimate(&mut self, league: &str, item: &Item) -> Result<Estimate, &'static str> {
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
            let compressed = fs::read(self.path.join(format!("{category}.gz")))
                .map_err(|_| "Нет выборки для категории")?;
            let mut raw = Vec::new();
            GzDecoder::new(&compressed[..])
                .take(32 << 20)
                .read_to_end(&mut raw)
                .map_err(|_| "Ошибка чтения выборки")?;
            let samples = serde_json::from_slice(&raw).map_err(|_| "Неверный формат выборки")?;
            self.loaded = Some((category, samples));
        }
        let samples = &self.loaded.as_ref().unwrap().1;
        samples.compare(item, &index.date)
    }
}

impl Samples {
    fn compare(&self, item: &Item, date: &str) -> Result<Estimate, &'static str> {
        let mut filters = Vec::new();
        let mut missing = false;
        let mut original = true;
        for stat in item
            .stats
            .iter()
            .filter(|s| s.selected && s.id != "map_filters.map_tier")
        {
            original &= stat.min == stat.value;
            if let Some(id) = self.0.get(&stat.id) {
                filters.push((*id, stat.min, stat.value.unwrap_or(1.0)));
            } else {
                missing = true;
            }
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
            for &(id, min, target) in &filters {
                let Some(&(_, value)) = row.iter().find(|(i, _)| *i == id) else {
                    continue 'sample;
                };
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
        let cutoff = matches[matches.len().min(20) - 1].0;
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
            prices,
            date: date.into(),
            approximate,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Parser;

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
