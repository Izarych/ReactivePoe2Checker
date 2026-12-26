//! Rank by model importance, then check direction against actual asking prices.
use super::{Row, Samples, TABLES, decompress};
use crate::item::{Badge, Item, Rating, Stat, trade_ids};
use serde::Deserialize;
use std::{collections::HashMap, io, path::Path};

#[derive(Deserialize)]
struct Model {
    category: String,
    segment: Option<String>,
    r2: f64,
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    name: String,
    importance: f64,
}

#[derive(Deserialize)]
struct Catalog {
    schema_version: u32,
    categories: HashMap<String, Category>,
}

#[derive(Deserialize)]
struct Category {
    patterns: HashMap<String, Roll>,
}

#[derive(Deserialize)]
struct Roll {
    maximum_roll: f64,
}

#[derive(Clone, Copy)]
struct Factor {
    rank: usize,
    importance: f64,
    maximum: Option<f64>,
}

#[derive(Default)]
pub(super) struct Guide(HashMap<String, HashMap<String, Factor>>);

impl Guide {
    pub(super) fn load(path: &Path) -> io::Result<Self> {
        let models: Vec<Model> = serde_json::from_slice(&decompress(path, TABLES[0])?)?;
        let catalog: Catalog = serde_json::from_slice(&decompress(path, TABLES[1])?)?;
        if catalog.schema_version != 1 || catalog.categories.is_empty() || models.is_empty() {
            return Err(io::Error::other("Unsupported StashSage tables"));
        }
        let ids = trade_ids();
        let mut guide = HashMap::new();
        for mut model in models {
            let key = match &model.segment {
                Some(segment) => format!("{}_{segment}", model.category),
                None => model.category.clone(),
            };
            let category = catalog.categories.get(&model.category.replace('-', "_"));
            let mut factors = HashMap::new();
            model
                .features
                .sort_by(|a, b| b.importance.total_cmp(&a.importance));
            for (i, feature) in model.features.iter().enumerate() {
                if !(0.0..=1.0).contains(&feature.importance) {
                    return Err(io::Error::other("Invalid feature importance"));
                }
                if model.r2 <= 0.0 || feature.importance == 0.0 {
                    continue;
                }
                let name = feature.name.trim().to_lowercase().replace("+#", "#");
                let Some(keys) = ids.get(&name) else { continue };
                let maximum = category
                    .and_then(|c| c.patterns.get(&name))
                    .map(|r| r.maximum_roll)
                    .filter(|v| *v > 0.);
                let factor = Factor {
                    rank: i + 1,
                    importance: feature.importance,
                    maximum,
                };
                for id in keys {
                    if matches!(
                        id.split_once('.'),
                        Some(("explicit" | "fractured" | "desecrated" | "crafted", _))
                    ) {
                        factors.insert(id.clone(), factor);
                    }
                }
            }
            guide.insert(key, factors);
        }
        if guide.values().all(HashMap::is_empty) {
            return Err(io::Error::other("No matching Trade IDs"));
        }
        Ok(Self(guide))
    }

    pub(super) fn covers(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub(super) fn rate(&self, key: &str, samples: &Samples, item: &mut Item) {
        let Some(factors) = self.0.get(key) else {
            return;
        };
        let modifiers: Vec<_> = item
            .stats
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                Some((
                    i,
                    *samples.0.get(&s.id)?,
                    s.value.unwrap_or(1.),
                    *factors.get(&s.id)?,
                ))
            })
            .collect();
        // Avoid unbounded work on arbitrary pasted text.
        if modifiers.len() > 16 {
            return;
        }
        for &(i, id, value, factor) in &modifiers {
            let stat = &mut item.stats[i];
            if value <= 0. {
                continue;
            }
            // Check whether the roll stays valuable alongside the most important
            // other property. Use this evidence only to break close Auto choices.
            let companion = modifiers
                .iter()
                .filter(|m| m.1 != id)
                .min_by_key(|m| m.3.rank)
                .map(|m| (m.1, m.2 * 0.8));
            let mut prices = Groups::default();
            let mut paired = Groups::default();
            for Row(price, row) in &samples.1 {
                let roll = row.iter().find(|r| r.0 == id).map(|r| r.1);
                prices.push(roll, value, *price);
                if companion
                    .is_some_and(|(other, min)| row.iter().any(|&(k, v)| k == other && v >= min))
                {
                    paired.push(roll, value, *price);
                }
            }
            if let Some(ratio) = prices.ratio() {
                let combo = paired.ratio().is_some_and(|r| r >= 1.5);
                stat.rating = Some(factor.rating(stat, ratio, prices.high.len(), combo));
            }
        }
    }
}

#[derive(Default)]
struct Groups {
    high: Vec<f64>,
    lower: Vec<f64>,
    absent: Vec<f64>,
}

impl Groups {
    fn push(&mut self, roll: Option<f64>, target: f64, price: f64) {
        match roll {
            Some(v) if v >= target => self.high.push(price),
            Some(_) => self.lower.push(price),
            None => self.absent.push(price),
        }
    }

    fn ratio(&mut self) -> Option<f64> {
        // Fixed-value modifiers have no weaker roll to compare with.
        let reference = if self.lower.is_empty() {
            &mut self.absent
        } else {
            &mut self.lower
        };
        if self.high.len() < 20 || reference.len() < 20 {
            return None;
        }
        Some(median(&mut self.high) / median(reference))
    }
}

fn median(prices: &mut [f64]) -> f64 {
    let mid = prices.len() / 2;
    let even = prices.len().is_multiple_of(2);
    let (low, value, _) = prices.select_nth_unstable_by(mid, f64::total_cmp);
    if even {
        (*value + low.iter().copied().fold(0., f64::max)) / 2.
    } else {
        *value
    }
}

impl Factor {
    fn rating(self, stat: &Stat, ratio: f64, count: usize, combo: bool) -> Rating {
        let quality = match (stat.value, self.maximum) {
            (Some(value), Some(max)) => (value / max).min(1.),
            (None, _) => 1.,
            _ => 0.,
        };
        let top = match stat.tier {
            Some(t) => t == 1,
            None => quality >= 0.9,
        };
        let influential = self.importance >= 0.05 && self.rank <= 5;
        let badge = if top && influential && ratio >= 2. && count >= 50 {
            Badge::Diamond
        } else if (top || (influential && quality >= 0.8))
            && self.importance >= 0.01
            && ratio >= 1.5
        {
            Badge::Star
        } else {
            Badge::None
        };
        let bonus = if ratio >= 1.25 {
            (self.importance * 500.).min(25.) as u8
                + (quality * 20.) as u8
                + if combo { 10 } else { 0 }
        } else {
            0
        };
        Rating {
            badge,
            rank: self.rank,
            count,
            bonus,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Parser;

    #[test]
    fn sparse_or_unpopular_rolls_do_not_earn_badges() {
        let mut item = Parser::default().parse(
            "Rarity: Rare\nGold Ring\n--------\n{ Prefix Modifier (Tier: 1) }\n+130 to maximum Life",
        ).unwrap();
        let id = item.stats[0].id.clone();
        let factor = Factor {
            rank: 1,
            importance: 0.2,
            maximum: Some(139.),
        };
        let guide = Guide(HashMap::from([(
            "ring".into(),
            HashMap::from([(id.clone(), factor)]),
        )]));
        let mut samples = Samples(HashMap::from([(id, 0)]), vec![]);
        samples
            .1
            .extend((0..50).map(|_| Row(100., vec![(0, 110.)])));
        samples
            .1
            .extend((0..19).map(|_| Row(1000., vec![(0, 130.)])));
        guide.rate("ring", &samples, &mut item);
        assert!(item.stats[0].rating.is_none());
        samples.1.extend((0..50).map(|_| Row(10., vec![(0, 130.)])));
        guide.rate("ring", &samples, &mut item);
        assert_eq!(item.stats[0].rating.unwrap().badge, Badge::None);
    }

    #[test]
    fn compares_fixed_mods_against_absence_and_ignores_outliers() {
        let mut groups = Groups::default();
        for _ in 0..20 {
            groups.push(None, 1., 10.);
            groups.push(Some(1.), 1., 20.);
        }
        groups.push(Some(1.), 1., 1_000_000.);
        assert_eq!(groups.ratio(), Some(2.));
        groups.push(Some(0.5), 1., 1.);
        assert_eq!(groups.ratio(), None);
    }
}
