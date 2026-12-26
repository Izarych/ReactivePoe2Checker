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
    armour: String,
    evasion: String,
    shield: String,
    sockets: String,
    requires: String,
    tier: String,
    corrupted: String,
    unidentified: String,
}

static LANGUAGES: LazyLock<Vec<Labels>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/languages.json")).unwrap());
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[+-]?[0-9]+(?:[.,][0-9]+)?").unwrap());
// Advanced descriptions attach the possible roll to each actual value,
// e.g. "Adds 20(16-20) to 29(25-31) Cold damage to Attacks".
static ROLL_RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"([0-9])[(（]([+-]?[0-9]+(?:[.,][0-9]+)?)\s*[-–—]\s*([+-]?[0-9]+(?:[.,][0-9]+)?)[)）]",
    )
    .unwrap()
});
// Localized advanced modifier headers place the tier inside parentheses.
static TIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[(（][^()（）0-9]*?([1-9][0-9]?)[^()（）0-9]*[)）]").unwrap());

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

pub fn trade_ids() -> HashMap<String, Vec<String>> {
    let mut ids = HashMap::<_, Vec<_>>::new();
    for (name, templates) in dictionary("en").1 {
        let key = name.trim().to_lowercase().replace("+#", "#");
        ids.entry(key)
            .or_default()
            .extend(templates.into_iter().map(|t| t.0));
    }
    ids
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
    pub details: Vec<Stat>,
    pub unmatched: Vec<String>,
    pub original: String,
}

pub struct Stat {
    pub label: String,
    pub id: String,
    pub selected: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub value: Option<f64>,
    pub tier: Option<u8>,
    pub ranges: Vec<(f64, f64)>,
    pub parts: Vec<(String, Option<u8>)>,
    pub rating: Option<Rating>,
    priority: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Badge {
    #[default]
    None,
    Star,
    Diamond,
}

#[derive(Clone, Copy)]
pub struct Rating {
    pub badge: Badge,
    pub rank: usize,
    pub count: usize,
    pub bonus: u8,
}

impl Stat {
    fn new(line: &str, id: &str, value: Option<f64>, priority: u8) -> Self {
        Self {
            label: line.into(),
            id: id.into(),
            selected: false,
            min: value,
            max: None,
            value,
            tier: None,
            ranges: vec![],
            parts: vec![],
            rating: None,
            priority,
        }
    }

    // Advanced copy splits a hybrid and a pure affix into separate lines.
    // Trade filters one combined value for a given domain and stat ID.
    fn combine(&mut self, other: Stat) {
        let mut totals = values(&self.label);
        let extra = values(&other.label);
        if !(1..=2).contains(&totals.len())
            || totals.len() != extra.len()
            || NUMBER.find_iter(&self.label).count() != totals.len()
        {
            return;
        }
        for (total, add) in totals.iter_mut().zip(extra) {
            *total = ((*total + add) * 10000.).round() / 10000.;
        }
        if self.parts.is_empty() {
            self.parts.push((self.label.clone(), self.tier.take()));
        }
        self.parts.push((other.label, other.tier));
        self.ranges.extend(other.ranges);
        self.value = Some(totals.iter().sum::<f64>() / totals.len() as f64);
        self.min = self.value;
        let mut numbers = totals.into_iter();
        self.label = NUMBER
            .replace_all(&self.label, |c: &regex::Captures<'_>| {
                let v = numbers.next().unwrap();
                let text = if c[0].starts_with('+') {
                    format!("{v:+}")
                } else {
                    v.to_string()
                };
                if c[0].contains(',') {
                    text.replace('.', ",")
                } else {
                    text
                }
            })
            .into_owned();
    }

    pub fn reset_range(&mut self) {
        if self.id == "req_filters.lvl" {
            self.min = None;
            self.max = self.value;
        } else {
            self.min = self.value;
            // A lower bound of zero alone would match every quality.
            self.max = (self.id == QUALITY && self.value == Some(0.)).then_some(0.);
        }
    }

    fn elemental_resistances(&self) -> u8 {
        match self.id.split_once(".stat_").map(|(_, key)| key) {
            Some(
                "3372524247" | "4220027924" | "1671376347" | "3393628375" | "3465022881"
                | "378817135",
            ) => 1,
            Some("2915988346" | "3441501978" | "4277795662") => 2,
            Some("2901986750") => 3,
            _ => 0,
        }
    }
}

pub const TOTAL_RES: &str = "pseudo.pseudo_total_elemental_resistance";
pub const ILVL: &str = "type_filters.ilvl";
pub const QUALITY: &str = "type_filters.quality";

impl Item {
    pub fn use_total_resistance(&mut self) {
        for stat in &mut self.stats {
            if stat.elemental_resistances() > 0 {
                stat.selected = false;
            }
        }
    }

    pub fn can_relax(&self) -> bool {
        self.stats
            .iter()
            .chain(self.details.iter().filter(|s| s.id == TOTAL_RES))
            .any(|s| s.selected && s.min.is_some())
    }

    pub fn relax_selected(&mut self) {
        // The base's item level, quality and sockets are independent constraints.
        for stat in self
            .stats
            .iter_mut()
            .chain(self.details.iter_mut().filter(|s| s.id == TOTAL_RES))
            .filter(|s| s.selected)
        {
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
        for detail in &mut self.details {
            detail.selected = false;
            detail.reset_range();
        }
        let mut stats = self.stats.iter_mut().collect::<Vec<_>>();
        stats.sort_by_key(|s| {
            let badge = s.rating.map(|r| r.badge).unwrap_or_default();
            let bonus = s.rating.map(|r| r.bonus).unwrap_or_default();
            std::cmp::Reverse((badge, s.priority >= 50, s.priority.saturating_add(bonus)))
        });
        for (i, stat) in stats.into_iter().enumerate() {
            stat.selected = i < 3
                && (stat.priority >= 50 || stat.rating.is_some_and(|r| r.badge != Badge::None));
            stat.reset_range();
        }
    }
}

fn property(line: &str) -> Option<(&str, &str)> {
    line.split_once([':', '：'])
        .map(|(k, v)| (k.trim(), v.trim()))
}

fn quality_label(key: &str, label: &str) -> bool {
    // Catalysts add a modifier family, e.g. "Quality (Physical Modifiers)".
    key.strip_prefix(label)
        .is_some_and(|suffix| suffix.is_empty() || suffix.trim_start().starts_with(['(', '（']))
}

fn values(line: &str) -> Vec<f64> {
    NUMBER
        .find_iter(line)
        .filter_map(|m| m.as_str().replace(',', ".").parse::<f64>().ok())
        .filter(|n| n.is_finite() && n.abs() < 1e9)
        .collect()
}

fn modifier_kind(header: &str) -> &'static str {
    let prefix = header.split(['"', '(', '—']).next().unwrap_or_default();
    for word in prefix.split_whitespace() {
        match word {
            "Implicit" => return "implicit",
            "Enchant" | "Enchantment" => return "enchant",
            "Rune" => return "rune",
            "Desecrated" => return "desecrated",
            "Fractured" => return "fractured",
            "Crafted" => return "crafted",
            "Sanctum" => return "sanctum",
            _ => {}
        }
    }
    "explicit"
}

fn modifier(line: &str, dict: &Dictionary, equipment: bool, header_kind: &str) -> Option<Stat> {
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
        .unwrap_or((line, header_kind));
    let template = NUMBER.replace_all(text, "#");
    let choices = dict.1.get(template.as_ref()).or_else(|| dict.1.get(text))?;
    let Template(id, weight, local) = choices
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
    } else if *local && *weight == 65 {
        // Prefer elemental resistances to a tied local defence roll.
        60
    } else {
        *weight
    };
    let mut stat = Stat::new(line, id, value, priority);
    if kind != "explicit" && line == text {
        stat.label = format!("{line} ({kind})");
    }
    Some(stat)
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
            details: vec![],
            unmatched: vec![],
            original: input.trim().into(),
        };
        let body = &lines[end + 1..];
        let equipment = item.category.as_deref().is_some_and(|class| {
            class.starts_with("weapon.")
                || (class.starts_with("armour.") && class != "armour.quiver")
        });
        let mut kind = "explicit";
        let mut tier = None;
        let mut group = 0;
        let mut groups = HashMap::new();
        for &raw in body {
            if raw.starts_with("--------") {
                kind = "explicit";
                tier = None;
                group = 0;
                groups.clear();
                continue;
            }
            if raw.starts_with('{') {
                group += 1;
                kind = modifier_kind(raw);
                tier = TIER.captures(raw).and_then(|c| c[1].parse().ok());
                continue;
            }
            let cleaned = ROLL_RANGE.replace_all(raw, "$1");
            let line = cleaned.as_ref();
            if let Some((key, raw)) = property(line) {
                let gear = matches!(rarity, "Rare" | "Magic" | "Normal" | "Unique");
                let field = if key == labels.ilvl {
                    ILVL
                } else if quality_label(key, &labels.quality) {
                    QUALITY
                } else if gear && key == labels.armour {
                    "equipment_filters.ar"
                } else if gear && key == labels.evasion {
                    "equipment_filters.ev"
                } else if gear && key == labels.shield {
                    "equipment_filters.es"
                } else if equipment && key == labels.sockets {
                    "equipment_filters.rune_sockets"
                } else if gear
                    && (key == labels.level
                        || (key == labels.requires && raw.starts_with(&labels.level)))
                {
                    "req_filters.lvl"
                } else if key == labels.tier {
                    "map_filters.map_tier"
                } else if key == labels.level && rarity == "Gem" {
                    "misc_filters.gem_level"
                } else {
                    continue;
                };
                let value = if field == "equipment_filters.rune_sockets" {
                    let sockets = raw.chars().filter(|&ch| ch == 'S').count();
                    (sockets > 0).then_some(sockets as f64)
                } else {
                    values(raw).first().copied()
                };
                let detail = matches!(field, ILVL | QUALITY | "req_filters.lvl")
                    || field.starts_with("equipment_filters.");
                let list = if detail {
                    &mut item.details
                } else {
                    &mut item.stats
                };
                if let Some(v) = value
                    && !list.iter().any(|s| s.id == field)
                {
                    list.push(Stat::new(line, field, Some(v), 100));
                }
                continue;
            }
            if let Some(mut stat) = modifier(line, dict, equipment, kind) {
                stat.tier = tier;
                stat.ranges = ROLL_RANGE
                    .captures_iter(raw)
                    .filter_map(|c| {
                        Some((
                            c[2].replace(',', ".").parse().ok()?,
                            c[3].replace(',', ".").parse().ok()?,
                        ))
                    })
                    .collect();
                let previous = groups.insert(stat.id.clone(), group);
                if let Some(existing) = item.stats.iter_mut().find(|s| s.id == stat.id) {
                    if previous.is_some_and(|last| last > 0 && last != group) {
                        existing.combine(stat);
                    }
                } else {
                    item.stats.push(stat);
                }
            } else if NUMBER.is_match(line) && !line.starts_with('(') {
                item.unmatched.push(line.into());
            }
        }
        // The game omits the Quality line on unmodified items. Still offer
        // the search control for bases that can be improved.
        let can_improve = equipment
            || matches!(
                item.category.as_deref(),
                Some(
                    "accessory.ring"
                        | "accessory.amulet"
                        | "flask.life"
                        | "flask.mana"
                        | "flask.charm"
                )
            )
            || (rarity == "Gem" && !item.base.starts_with("Uncut "));
        if can_improve && !item.details.iter().any(|s| s.id == QUALITY) {
            item.details.push(Stat::new(
                &format!("{}: 0%", labels.quality),
                QUALITY,
                Some(0.),
                0,
            ));
        }
        let mut elements = 0;
        let mut total = 0.;
        for s in &item.stats {
            let count = s.elemental_resistances();
            elements += count as usize;
            total += s.value.unwrap_or_default() * count as f64;
        }
        if elements > 1 && total > 0. {
            item.details.push(Stat::new(
                "Сумма сопротивлений огню, холоду и молнии",
                TOTAL_RES,
                Some(total),
                0,
            ));
        }
        item.select_best();
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_life_is_one_filter_with_both_affixes_and_tiers() {
        let mut item = Parser::default()
            .parse(include_str!("../examples/talons.txt"))
            .unwrap();
        let life = &item.stats[2];
        assert_eq!(item.stats.len(), 6);
        assert_eq!(life.label, "+144 to maximum Life");
        assert_eq!(life.value, Some(144.));
        assert_eq!(life.min, Some(144.));
        assert!(life.selected);
        assert_eq!(life.tier, None);
        assert_eq!(
            life.parts,
            [
                ("+46 to maximum Life".into(), Some(1)),
                ("+98 to maximum Life".into(), Some(4))
            ]
        );
        assert_eq!(life.ranges, [(42., 49.), (80., 99.)]);
        item.relax_selected();
        assert_eq!(item.stats[2].min, Some(129.));
        item.select_best();
        assert_eq!(item.stats[2].min, Some(144.));
    }

    #[test]
    fn keep_domains_separate_and_ignore_duplicate_summary_lines() {
        let item = Parser::default()
            .parse(
                "Rarity: Rare\nGold Ring\n--------\n\
            +15% to Cold Resistance (implicit)\n--------\n\
            { Suffix Modifier (Tier: 2) }\n+36% to Cold Resistance\n+36% to Cold Resistance\n\
            --------\n+36% to Cold Resistance",
            )
            .unwrap();
        assert_eq!(item.stats.len(), 2);
        assert_eq!(item.stats[0].value, Some(15.));
        assert_eq!(item.stats[1].value, Some(36.));
    }

    #[test]
    fn localized_level_requirements_and_equipment_are_optional() {
        let item = Parser::default()
            .parse(
                "Редкость: Редкий\nПолированные перчатки\n--------\n\
            Качество: +20%\nБроня: 93\nУклонение: 51\nЭнергетический щит: 21\n--------\n\
            Требуется: Уровень 54, 37 Сила\n--------\nГнезда: S S\n--------\nУровень предмета: 82",
            )
            .unwrap();
        assert!(item.details.iter().all(|s| !s.selected));
        let fields: HashMap<_, _> = item
            .details
            .iter()
            .map(|s| (s.id.as_str(), (s.min, s.max)))
            .collect();
        assert_eq!(fields[ILVL], (Some(82.), None));
        assert_eq!(fields["req_filters.lvl"], (None, Some(54.)));
        assert_eq!(fields["equipment_filters.ar"].0, Some(93.));
        assert_eq!(fields["equipment_filters.ev"].0, Some(51.));
        assert_eq!(fields["equipment_filters.es"].0, Some(21.));
        assert_eq!(fields["equipment_filters.rune_sockets"].0, Some(2.));
        assert_eq!(fields["type_filters.quality"].0, Some(20.));
    }

    #[test]
    fn quality_can_be_selected_even_when_the_game_omits_zero() {
        let mut parser = Parser::default();
        for (rarity, base) in [
            ("Rare", "Hardened Bracers"),
            ("Normal", "Crude Bow"),
            ("Magic", "Gold Ring"),
            ("Unique", "Astramentis"),
            ("Normal", "Ultimate Mana Flask"),
            ("Magic", "Thawing Charm"),
            ("Gem", "Fireball"),
        ] {
            let item = parser
                .parse(&format!("Rarity: {rarity}\n{base}\n--------\n"))
                .unwrap();
            let quality = item.details.iter().find(|s| s.id == QUALITY).unwrap();
            assert!(!quality.selected);
            assert_eq!((quality.min, quality.max), (Some(0.), Some(0.)));
        }
        for (rarity, base) in [
            ("Rare", "Heavy Belt"),
            ("Rare", "Broadhead Quiver"),
            ("Rare", "Ruby"),
            ("Currency", "Divine Orb"),
            ("Gem", "Uncut Skill Gem"),
        ] {
            let item = parser
                .parse(&format!("Rarity: {rarity}\n{base}\n--------\n"))
                .unwrap();
            assert!(!item.details.iter().any(|s| s.id == QUALITY), "{base}");
        }
    }

    #[test]
    fn catalyst_and_gem_quality_stay_separate_from_modifiers() {
        let mut parser = Parser::default();
        for input in [
            "Rarity: Rare\nGold Ring\n--------\nQuality (Physical Modifiers): +18% (augmented)",
            "Редкость: Редкий\nКольцо с аметистом\n--------\nКачество (здоровье): +18%",
            "Rarity: Gem\nFireball\n--------\nLevel: 19\nQuality: +18%",
        ] {
            let mut item = parser.parse(input).unwrap();
            assert!(!item.stats.iter().any(|s| s.id == QUALITY));
            let mut fields = item.details.iter_mut().filter(|s| s.id == QUALITY);
            let quality = fields.next().unwrap();
            assert!(fields.next().is_none());
            assert!(!quality.selected);
            assert_eq!(quality.min, Some(18.));
            quality.selected = true;
            quality.min = Some(15.);
            quality.max = Some(20.);
            item.relax_selected();
            let quality = item.details.iter().find(|s| s.id == QUALITY).unwrap();
            assert_eq!((quality.min, quality.max), (Some(15.), Some(20.)));
            item.select_best();
            let quality = item.details.iter().find(|s| s.id == QUALITY).unwrap();
            assert!(!quality.selected);
            assert_eq!((quality.min, quality.max), (Some(18.), None));
        }
    }

    #[test]
    fn advanced_gloves_keep_values_and_pick_life_and_resistances() {
        let input = "Item Class: Gloves\r\nRarity: Rare\r\nTest Talons\r\nHardened Bracers\r\n--------\r\n\
            Evasion Rating: 343 (augmented)\r\n--------\r\nItem Level: 82\r\n--------\r\n\
            { Prefix Modifier (Tier: 2) }\n+119(110-125) to Evasion Rating\r\n\
            { Prefix Modifier (Tier: 3) }\n41(39-42)% increased Evasion Rating\r\n\
            { Prefix Modifier (Tier: 1) — Life }\n+144(140-159) to maximum Life\r\n\
            { Suffix Modifier (Tier: 2) }\n+35(31-35) to Dexterity\r\n\
            { Suffix Modifier (Tier: 5) }\n+23(21-25)% to Fire Resistance\r\n\
            { Suffix Modifier (Tier: 2) }\n+40(36-40)% to Cold Resistance\r\n\
            --------\r\nNote: ~price 1 divine";
        let item = Parser::default().parse(input).unwrap();
        assert!(item.unmatched.is_empty());
        assert_eq!(item.stats.len(), 6);
        assert_eq!(item.details.len(), 4);
        assert_eq!(item.stats[0].id, "explicit.stat_53045048");
        assert_eq!(item.stats[1].id, "explicit.stat_124859000");
        assert_eq!(item.stats[1].label, "41% increased Evasion Rating");
        assert_eq!(
            item.stats
                .iter()
                .filter(|s| s.selected)
                .map(|s| s.min.unwrap())
                .collect::<Vec<_>>(),
            [144., 23., 40.]
        );
        assert_eq!(item.original, input);
    }

    #[test]
    fn advanced_headers_and_multiple_ranges_are_not_rolls() {
        let item = Parser::default().parse("Rarity: Rare\nTest\nGold Ring\n--------\n\
            { Implicit Modifier }\n13(6-15)% increased Rarity of Items found\n--------\n\
            { Fractured Prefix Modifier (Tier: 1) }\nAdds 29(25-29) to 37(37-45) Fire damage to Attacks\n\
            { Desecrated Prefix Modifier (Tier: 1) }\n+157(140-159) to maximum Life\n\
            { Crafted Suffix Modifier (Tier: 1) }\n15(15-18)% increased Rarity of Items found\n\
            { Suffix Modifier (Tier: 3) }\n+29(26-30)% to Cold Resistance").unwrap();
        assert!(item.unmatched.is_empty());
        assert_eq!(item.stats[0].id, "implicit.stat_3917489142");
        assert!(!item.stats[0].selected);
        assert_eq!(item.stats[1].id, "fractured.stat_1573130764");
        assert_eq!(item.stats[1].min, Some(33.));
        assert_eq!(item.stats[1].tier, Some(1));
        assert_eq!(item.stats[1].ranges, [(25., 29.), (37., 45.)]);
        assert_eq!(item.stats[0].tier, None);
        assert_eq!(item.stats[2].id, "desecrated.stat_3299347043");
        assert_eq!(item.stats[2].min, Some(157.));
        assert_eq!(item.stats[3].id, "crafted.stat_3917489142");
        assert_eq!(item.stats[4].id, "explicit.stat_4220027924");
        assert_eq!(
            ROLL_RANGE.replace_all("1.5(1.0-2.0)% (implicit)", "$1"),
            "1.5% (implicit)"
        );
    }

    #[test]
    fn hybrid_modifiers_keep_their_header_until_the_next_modifier() {
        let item = Parser::default().parse("Item Class: Boots\r\nRarity: Rare\r\nTest\r\nFortress Sabatons\r\n--------\r\n\
            +18% to Lightning Resistance (rune)\r\n--------\r\n\
            { Prefix Modifier \"Warlord's\" (Tier: 1) }\n39(39-42)% increased Armour and Evasion\n+124(95-136) to Stun Threshold\r\n\
            { Crafted Prefix Modifier \"Rotund\" (Tier: 3) — Life }\n+102(100-119) to maximum Life\r\n\
            { Fractured Suffix Modifier (Tier: 4) }\n+30(26-30)% to Fire Resistance\r\n\
            --------\r\n+21(21-25)% to Lightning Resistance").unwrap();
        assert!(item.unmatched.is_empty());
        assert_eq!(item.stats.len(), 6);
        assert!(!item.stats[0].selected);
        assert_eq!(item.stats[1].id, "explicit.stat_2451402625");
        assert_eq!(item.stats[2].id, "explicit.stat_915769802");
        assert_eq!(item.stats[2].min, Some(124.));
        assert_eq!(item.stats[2].tier, Some(1));
        assert_eq!(item.stats[3].tier, Some(3));
        assert_eq!(item.stats[5].tier, None);
        assert_eq!(item.stats[3].id, "crafted.stat_3299347043");
        assert_eq!(item.stats[4].id, "fractured.stat_3372524247");
        assert!(item.stats[5].id.starts_with("explicit."));
    }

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
