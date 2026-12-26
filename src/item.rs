use flate2::read::GzDecoder;
use regex::Regex;
use serde::Deserialize;
use std::{collections::HashMap, io::Read, sync::LazyLock};

#[derive(Deserialize)]
struct Labels {
    language: String,
    rarity: String,
    values: HashMap<String, String>,
    level: String,
    ilvl: String,
    quality: String,
    tier: String,
    corrupted: String,
    unidentified: String,
}

static LANGUAGES: LazyLock<Vec<Labels>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/languages.json")).unwrap());
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[+-]?[0-9]+(?:[.,][0-9]+)?").unwrap());

#[derive(Deserialize)]
struct Entry(String, String, Option<u32>, Option<String>); // Name, base, Scout ID, category

#[derive(Deserialize)]
struct Template(String, u8, bool); // Trade ID, priority, local modifier

#[derive(Deserialize)]
struct Dictionary(HashMap<String, Entry>, HashMap<String, Vec<Template>>);

fn dictionary(language: &str) -> Dictionary {
    macro_rules! packs {
        ($($code:literal),*) => {
            match language {
                $($code => include_bytes!(concat!("../data/", $code, ".json.gz")).as_slice(),)*
                _ => unreachable!("missing language pack"),
            }
        };
    }
    let compressed = packs!("en", "de", "es", "fr", "ja", "ko", "pt", "ru", "th", "zh");
    let mut bytes = Vec::new();
    GzDecoder::new(compressed).read_to_end(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[derive(Default)]
pub struct Parser {
    // Keep only the language used by the last item in memory.
    pack: Option<(&'static str, Dictionary)>,
}

pub struct Item {
    pub language: &'static str,
    pub title: String,
    pub rarity: String,
    pub base: String,
    pub category: Option<String>,
    pub unique: Option<String>,
    pub scout: Option<u32>,
    pub corrupted: bool,
    pub stats: Vec<Stat>,
    pub unmatched: Vec<String>,
    pub original: String,
}

pub struct Stat {
    pub label: String,
    pub id: String,
    pub selected: bool,
    pub min: Option<f64>,
    pub value: Option<f64>,
    priority: u8,
}

impl Stat {
    fn new(line: &str, id: &str, value: Option<f64>, priority: u8) -> Self {
        Self {
            label: line.into(),
            id: id.into(),
            selected: false,
            min: value,
            value,
            priority,
        }
    }
}

impl Item {
    pub fn relax_selected(&mut self) {
        for stat in self.stats.iter_mut().filter(|s| s.selected) {
            if let Some(min) = &mut stat.min {
                let relaxed = *min - min.abs() * 0.1;
                *min = if min.fract() == 0.0 {
                    relaxed.floor()
                } else {
                    (relaxed * 100.).round() / 100.
                };
            }
        }
    }

    pub fn select_best(&mut self) {
        let mut stats = self.stats.iter_mut().collect::<Vec<_>>();
        stats.sort_by_key(|s| std::cmp::Reverse(s.priority));
        for (i, stat) in stats.into_iter().enumerate() {
            stat.selected = i < 3 && stat.priority >= 50;
            stat.min = stat.value;
        }
    }
}

fn property(line: &str) -> Option<(&str, &str)> {
    line.split_once([':', '：'])
        .map(|(k, v)| (k.trim(), v.trim()))
}

fn values(line: &str) -> Vec<f64> {
    NUMBER
        .find_iter(line)
        .filter_map(|m| m.as_str().replace(',', ".").parse::<f64>().ok())
        .filter(|n| n.is_finite() && n.abs() < 1e9)
        .collect()
}

fn modifier(line: &str, dict: &Dictionary, equipment: bool) -> Option<Stat> {
    let (text, kind) = line
        .rsplit_once(" (")
        .and_then(|(text, suffix)| Some((text, suffix.strip_suffix(')')?)))
        .filter(|(_, s)| {
            matches!(
                *s,
                "implicit"
                    | "enchant"
                    | "rune"
                    | "desecrated"
                    | "fractured"
                    | "crafted"
                    | "sanctum"
            )
        })
        .unwrap_or((line, "explicit"));
    let template = NUMBER.replace_all(text, "#");
    let choices = dict.1.get(template.as_ref()).or_else(|| dict.1.get(text))?;
    let Template(id, weight, _) = choices
        .iter()
        .filter(|t| t.0.split_once('.').is_some_and(|(k, _)| k == kind))
        .max_by_key(|t| t.2 == equipment)?;
    let numbers = values(text);
    let value = match numbers.as_slice() {
        [v] => Some(*v),
        [a, b] => Some((a + b) / 2.0),
        _ => None,
    };
    let priority = if kind == "implicit" || kind == "rune" {
        0
    } else {
        *weight
    };
    Some(Stat::new(line, id, value, priority))
}

impl Parser {
    pub fn parse(&mut self, input: &str) -> Result<Item, &'static str> {
        if input.len() > 64 * 1024 {
            return Err("Описание слишком длинное");
        }
        let lines: Vec<_> = input
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let (index, labels, rarity) = lines
            .iter()
            .take(6)
            .enumerate()
            .find_map(|(i, line)| {
                let (key, value) = property(line)?;
                let labels = LANGUAGES.iter().find(|l| l.rarity == key)?;
                Some((i, labels, labels.values.get(value)?.as_str()))
            })
            .ok_or("Нет описания PoE 2. Наведите мышь на предмет и повторите проверку.")?;
        let start = index + 1;
        let end = lines[start..]
            .iter()
            .position(|s| s.starts_with("--------"))
            .ok_or("Не найдено описание свойств предмета")?
            + start;
        let names = &lines[start..end];
        if names.is_empty() || names.len() > 3 || names.iter().any(|s| s.len() > 512) {
            return Err("Не удалось определить название предмета");
        }
        let language = labels.language.as_str();
        if self.pack.as_ref().map(|p| p.0) != Some(language) {
            self.pack = Some((language, dictionary(language)));
        }
        let dict = &self.pack.as_ref().unwrap().1;
        let title = names[0];
        let base = names[names.len() - 1];
        let unidentified = lines.contains(&labels.unidentified.as_str());
        let is_unique = rarity == "Unique" && !unidentified;
        let entry = if is_unique {
            dict.0.get(&format!("u:{title}"))
        } else {
            dict.0.get(&format!("b:{base}")).or_else(|| {
                // Magic names include an affix. Prefer the longest matching base.
                if rarity != "Magic" && rarity != "Normal" {
                    return None;
                }
                dict.0
                    .iter()
                    .filter_map(|(key, entry)| {
                        let name = key.strip_prefix("b:")?;
                        (name.len() >= 3 && base.contains(name)).then_some((name.len(), entry))
                    })
                    .max_by_key(|(len, _)| *len)
                    .map(|(_, e)| e)
            })
        };
        let mut item = Item {
            language,
            title: title.into(),
            rarity: rarity.into(),
            base: entry.map(|e| e.1.as_str()).unwrap_or(base).into(),
            category: entry.and_then(|e| e.3.clone()),
            unique: is_unique.then(|| entry.map(|e| e.0.as_str()).unwrap_or(title).into()),
            scout: if unidentified || matches!(rarity, "Magic" | "Rare") {
                None
            } else {
                entry.and_then(|e| e.2)
            },
            corrupted: lines.contains(&labels.corrupted.as_str()),
            stats: vec![],
            unmatched: vec![],
            original: input.trim().into(),
        };
        let body = &lines[end + 1..];
        let equipment = item.category.as_deref().is_some_and(|class| {
            class.starts_with("weapon.")
                || (class.starts_with("armour.") && class != "armour.quiver")
        });
        for &line in body {
            if line.starts_with("--------") || line.starts_with('{') {
                continue;
            }
            if let Some((key, raw)) = property(line) {
                let field = if key == labels.ilvl {
                    "type_filters.ilvl"
                } else if key == labels.quality {
                    "type_filters.quality"
                } else if key == labels.tier {
                    "map_filters.map_tier"
                } else if key == labels.level && rarity == "Gem" {
                    "misc_filters.gem_level"
                } else {
                    continue;
                };
                if let Some(v) = values(raw).first()
                    && !item.stats.iter().any(|s| s.id == field)
                {
                    let stat = Stat::new(
                        line,
                        field,
                        Some(*v),
                        if field.starts_with("type_filters.") {
                            20
                        } else {
                            100
                        },
                    );
                    item.stats.push(stat);
                }
                continue;
            }
            if let Some(stat) = modifier(line, dict, equipment) {
                if !item.stats.iter().any(|s| s.id == stat.id) {
                    item.stats.push(stat);
                }
            } else if NUMBER.is_match(line) && !line.starts_with('(') {
                item.unmatched.push(line.into());
            }
        }
        item.stats.sort_by_key(|s| s.id == "type_filters.ilvl");
        item.select_best();
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relax_uses_current_selection_and_auto_restores_rolls() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/ring.txt"))
            .unwrap();
        let original: Vec<_> = item.stats.iter().map(|s| (s.selected, s.min)).collect();
        item.stats[0].selected = true;
        item.stats[0].min = Some(10.);
        item.stats[1].selected = false;
        item.relax_selected();
        assert_eq!(item.stats[0].min, Some(9.));
        assert_eq!(item.stats[1].min, Some(85.));
        item.relax_selected();
        assert_eq!(item.stats[0].min, Some(8.));
        item.select_best();
        assert!(item.stats.iter().map(|s| (s.selected, s.min)).eq(original));
    }

    #[test]
    fn detects_every_language_and_translates_currency() {
        let mut parser = Parser::default();
        for labels in LANGUAGES.iter() {
            let dict = dictionary(&labels.language);
            let key = dict.0.iter().find(|(_, e)| e.0 == "Divine Orb").unwrap().0;
            let name = key.strip_prefix("b:").unwrap();
            let rarity = labels
                .values
                .iter()
                .find(|(_, v)| *v == "Currency")
                .unwrap()
                .0;
            let input = format!("{}： {rarity}\r\n{name}\r\n--------\r\n", labels.rarity);
            let item = parser.parse(&input).unwrap();
            assert_eq!(item.language, labels.language);
            assert_eq!(item.scout, Some(291));
        }
    }

    #[test]
    fn localized_mods_have_the_same_ids() {
        let item = Parser::default().parse("Редкость: Редкий\nБуря\nКольцо с аметистом\n--------\n+85 к максимуму здоровья\n+41% к сопротивлению огню").unwrap();
        assert_eq!(item.stats[0].id, "explicit.stat_3299347043");
        assert_eq!(item.stats[1].id, "explicit.stat_3372524247");
        assert_eq!(item.stats[0].min, Some(85.0));
        assert_eq!(item.scout, None);
    }

    #[test]
    fn known_uniques_only() {
        let mut parser = Parser::default();
        let item = parser
            .parse("Rarity: Unique\nHeadhunter\nHeavy Belt\n--------\nCorrupted")
            .unwrap();
        assert_eq!(item.scout, Some(22));
        assert!(item.corrupted);
        assert!(
            parser
                .parse("Rarity: Unique\nHeavy Belt\n--------\nUnidentified")
                .unwrap()
                .scout
                .is_none()
        );
        assert!(parser.parse("just text").is_err());
        assert!(parser.parse("Rarity: Rare\n--------").is_err());
    }
}
