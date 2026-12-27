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
    spirit: String,
    requires: String,
    tier: String,
    corrupted: String,
    twice_corrupted: String,
    mirrored: String,
    aps: String,
    crit: String,
    physical: String,
    elemental: Vec<String>,
    chaos: String,
    prefix: String,
    suffix: String,
    fractured: String,
    desecrated: String,
    crafted: String,
    implicit: String,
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
    pub pricing: Pricing,
    craftable: bool,
    affixes: usize,
    pub stats: Vec<Stat>,
    pub details: Vec<Stat>,
    pub unmatched: Vec<String>,
    pub original: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pricing {
    Craft,
    Quick,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModSource {
    Fractured,
    Desecrated,
    Crafted,
}

impl ModSource {
    pub fn from_domain(domain: &str) -> Option<Self> {
        match domain {
            "fractured" => Some(Self::Fractured),
            "desecrated" => Some(Self::Desecrated),
            "crafted" => Some(Self::Crafted),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fractured => "Fractured",
            Self::Desecrated => "Desecrated",
            Self::Crafted => "Crafted",
        }
    }
}

pub struct Stat {
    pub label: String,
    pub id: String,
    // Keep the original Trade ID for strict searches and the matching
    // explicit ID for comparisons that ignore how the affix was obtained.
    special: Option<(ModSource, String)>,
    pub exact_source: bool,
    pub selected: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub value: Option<f64>,
    pub tier: Option<u8>,
    pub affix: Option<char>,
    pub inverted: bool,
    pub ranges: Vec<(f64, f64)>,
    pub parts: Vec<(String, Option<u8>)>,
    pub rating: Option<Rating>,
    priority: u8,
}

pub struct SearchStat<'a> {
    pub id: &'a str,
    pub value: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub inverted: bool,
}

impl<'a> From<&'a Stat> for SearchStat<'a> {
    fn from(stat: &'a Stat) -> Self {
        Self {
            id: stat.trade_id(),
            value: stat.value,
            min: stat.min,
            max: stat.max,
            inverted: stat.inverted,
        }
    }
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
            special: None,
            exact_source: false,
            selected: false,
            min: value,
            max: None,
            value,
            tier: None,
            affix: None,
            inverted: false,
            ranges: vec![],
            parts: vec![],
            rating: None,
            priority,
        }
    }

    pub fn source(&self) -> Option<ModSource> {
        self.special.as_ref().map(|(source, _)| *source)
    }

    pub fn trade_id(&self) -> &str {
        match &self.special {
            Some((_, explicit)) if !self.exact_source => explicit,
            _ => &self.id,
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
            self.affix = None;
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

    pub fn is_total(&self) -> bool {
        matches!(self.id.as_str(), TOTAL_RES | TOTAL_ATTRIBUTES)
    }

    pub fn is_skill(&self) -> bool {
        self.id.starts_with("skill.")
    }
}

pub const TOTAL_RES: &str = "pseudo.pseudo_total_elemental_resistance";
pub const TOTAL_ATTRIBUTES: &str = "pseudo.pseudo_total_attributes";
pub const ILVL: &str = "type_filters.ilvl";
pub const QUALITY: &str = "type_filters.quality";
pub const SOCKETS: &str = "equipment_filters.rune_sockets";
pub const SPIRIT: &str = "equipment_filters.spirit";
pub const EMPTY_PREFIX: &str = "pseudo.pseudo_number_of_empty_prefix_mods";
pub const EMPTY_SUFFIX: &str = "pseudo.pseudo_number_of_empty_suffix_mods";

// A flat roll contributes once per affected attribute or element. Chaos
// never counts, even when it shares an affix with an elemental resistance.
pub fn total_contribution(id: &str) -> Option<(&'static str, u8)> {
    match id.split_once(".stat_")?.1 {
        "4080418644" | "3261801346" | "328541901" => Some((TOTAL_ATTRIBUTES, 1)),
        "538848803" | "1535626285" | "2300185227" => Some((TOTAL_ATTRIBUTES, 2)),
        "1379411836" | "2897413282" => Some((TOTAL_ATTRIBUTES, 3)),
        "3372524247" | "4220027924" | "1671376347" | "3393628375" | "3465022881" | "378817135" => {
            Some((TOTAL_RES, 1))
        }
        "2915988346" | "3441501978" | "4277795662" => Some((TOTAL_RES, 2)),
        "2901986750" => Some((TOTAL_RES, 3)),
        _ => None,
    }
}

impl Item {
    pub fn exchange_id(&self) -> Option<&'static str> {
        static IDS: LazyLock<HashMap<String, String>> =
            LazyLock::new(|| serde_json::from_str(include_str!("../data/exchange.json")).unwrap());
        if self.rarity != "Currency" {
            return None;
        }
        IDS.get(&self.base).map(String::as_str)
    }

    pub fn selected_modifiers(&self) -> Vec<SearchStat<'_>> {
        // Different sources of the same modifier can contribute to one
        // explicit total. Keep both editable so a strict search can split them.
        let mut selected: Vec<SearchStat<'_>> = Vec::new();
        for stat in self.stats.iter().filter(|s| s.selected) {
            let filter = SearchStat::from(stat);
            if let Some(total) = selected.iter_mut().find(|s| s.id == filter.id) {
                let add = |a: f64, b: f64| ((a + b) * 10000.).round() / 10000.;
                total.value = total.value.zip(filter.value).map(|(a, b)| add(a, b));
                total.min = match (total.min, filter.min) {
                    (Some(a), Some(b)) => Some(add(a, b)),
                    (a, b) => a.or(b),
                };
                total.max = total.max.zip(filter.max).map(|(a, b)| add(a, b));
            } else {
                selected.push(filter);
            }
        }
        selected
    }

    pub fn filter_corruption(&self) -> bool {
        self.corrupted
            || matches!(
                self.rarity.as_str(),
                "Rare" | "Magic" | "Normal" | "Unique" | "Gem"
            )
    }

    pub fn can_craft(&self) -> bool {
        self.craftable
    }

    pub fn is_equipment(&self) -> bool {
        self.category.as_deref().is_some_and(|c| {
            c.starts_with("armour.") || c.starts_with("weapon.") || c.starts_with("accessory.")
        })
    }

    pub fn heading(&self) -> &str {
        match self.rarity.as_str() {
            "Rare" | "Magic" | "Normal" => &self.base,
            _ => &self.title,
        }
    }

    pub fn select_total(&mut self, id: &str, enabled: bool) {
        if let Some(detail) = self.details.iter_mut().find(|s| s.id == id) {
            detail.selected = enabled;
            if enabled {
                for stat in &mut self.stats {
                    if total_contribution(&stat.id).is_some_and(|(group, _)| group == id) {
                        stat.selected = false;
                    }
                }
            }
        }
    }

    pub fn can_relax(&self) -> bool {
        self.stats
            .iter()
            .chain(self.details.iter().filter(|s| s.is_total()))
            .any(|s| s.selected && s.min.is_some())
    }

    pub fn relax_selected(&mut self) {
        // The base's item level, quality and sockets are independent constraints.
        for stat in self
            .stats
            .iter_mut()
            .chain(self.details.iter_mut().filter(|s| s.is_total()))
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
        // A sparse fractured base is valued for the affix that survives crafting.
        // A fully rolled item may already be worth more as finished equipment.
        let sparse = self.affixes <= 3 && self.stats.iter().any(|s| s.id.starts_with("fractured."));
        // A magic sceptre can have a full prefix and suffix but still be
        // traded as a base for its Spirit, sockets and built-in skill.
        let base = self.rarity == "Normal"
            || (self.rarity == "Magic"
                && (self.affixes <= 1
                    || self.details.iter().any(|d| {
                        d.id == SPIRIT || d.is_skill() || (d.id == SOCKETS && d.value >= Some(2.))
                    })));
        self.select_mode(if self.can_craft() && (base || sparse) {
            Pricing::Craft
        } else {
            Pricing::Quick
        });
    }

    pub fn select_mode(&mut self, mode: Pricing) {
        self.pricing = if self.can_craft() {
            mode
        } else {
            Pricing::Quick
        };
        for detail in &mut self.details {
            detail.selected = self.pricing == Pricing::Craft
                && (matches!(detail.id.as_str(), ILVL | SOCKETS | SPIRIT) || detail.is_skill());
            detail.reset_range();
        }
        if self.pricing == Pricing::Craft {
            for stat in &mut self.stats {
                stat.selected = stat.id.starts_with("fractured.");
                stat.exact_source = stat.selected;
                stat.reset_range();
            }
            return;
        }
        let mut stats = self.stats.iter_mut().collect::<Vec<_>>();
        stats.sort_by_key(|s| {
            let badge = s.rating.map(|r| r.badge).unwrap_or_default();
            let bonus = s.rating.map(|r| r.bonus).unwrap_or_default();
            std::cmp::Reverse((badge, s.priority >= 50, s.priority.saturating_add(bonus)))
        });
        for (i, stat) in stats.into_iter().enumerate() {
            stat.exact_source = false;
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

pub fn has_item_header(text: &str) -> bool {
    text.contains("--------")
        && text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(6)
            .filter_map(property)
            .any(|(key, _)| LANGUAGES.iter().any(|l| l.rarity == key))
}

fn granted_skill(key: &str, value: &str, dict: &Dictionary) -> Option<Stat> {
    let level = NUMBER.find(value)?;
    let template = format!("{key}: {}", NUMBER.replace(value, "#"));
    // Some skills have several different Trade IDs with identical names.
    // Avoid adding an ambiguous constraint to an automatic search.
    let [Template(id, _, _)] = dict.1.get(&template)?.as_slice() else {
        return None;
    };
    if !id.starts_with("skill.") {
        return None;
    }
    Some(Stat::new(
        &format!("{key}: {value}"),
        id,
        Some(level.as_str().parse().ok()?),
        0,
    ))
}

fn quality_label(key: &str, label: &str) -> bool {
    // Catalysts add a modifier family, e.g. "Quality (Physical Modifiers)".
    key.strip_prefix(label)
        .is_some_and(|suffix| suffix.is_empty() || suffix.trim_start().starts_with(['(', '（']))
}

// Trade lists these base effects under utilityMods, without a searchable
// hash. The clipboard uses the same text as an explicit equipment roll.
fn charm_effect(base: &str) -> Option<&'static str> {
    match base {
        "Golden Charm" => Some("explicit.stat_3917489142"),
        "Ruby Charm" => Some("explicit.stat_3372524247"),
        "Sapphire Charm" => Some("explicit.stat_4220027924"),
        "Topaz Charm" => Some("explicit.stat_1671376347"),
        "Amethyst Charm" => Some("explicit.stat_2923486259"),
        _ => None,
    }
}

pub(crate) fn values(line: &str) -> Vec<f64> {
    NUMBER
        .find_iter(line)
        .filter_map(|m| m.as_str().replace(',', ".").parse::<f64>().ok())
        .filter(|n| n.is_finite() && n.abs() < 1e9)
        .collect()
}

pub(crate) fn roll(text: &str) -> Option<f64> {
    match values(text).as_slice() {
        [v] => Some(*v),
        [a, b] => Some((a + b) / 2.),
        _ => None,
    }
}

// Some new weapon bases have a Trade name but no class in the embedded data.
// The game prints the class both in the header and above the weapon's damage.
fn weapon_class(line: &str) -> Option<&'static str> {
    let class = line.strip_prefix("Item Class: ").unwrap_or(line);
    match class.trim_end_matches('s') {
        "Two Hand Sword" | "Two-Handed Sword" => Some("weapon.twosword"),
        "One Hand Sword" | "One-Handed Sword" => Some("weapon.onesword"),
        "Two Hand Axe" | "Two-Handed Axe" => Some("weapon.twoaxe"),
        "One Hand Axe" | "One-Handed Axe" => Some("weapon.oneaxe"),
        "Two Hand Mace" | "Two-Handed Mace" => Some("weapon.twomace"),
        "One Hand Mace" | "One-Handed Mace" => Some("weapon.onemace"),
        "Dagger" => Some("weapon.dagger"),
        "Flail" => Some("weapon.flail"),
        "Claw" => Some("weapon.claw"),
        "Talisman" => Some("weapon.talisman"),
        "Fishing Rod" => Some("weapon.rod"),
        "Bow" => Some("weapon.bow"),
        "Crossbow" => Some("weapon.crossbow"),
        "Spear" => Some("weapon.spear"),
        "Quarterstaff" | "Quarterstave" => Some("weapon.warstaff"),
        "Wand" => Some("weapon.wand"),
        "Sceptre" => Some("weapon.sceptre"),
        "Staff" | "Stave" => Some("weapon.staff"),
        "Trap" => Some("weapon.trap"),
        _ => None,
    }
}

#[derive(Default)]
struct Weapon {
    physical: f64,
    elemental: f64,
    chaos: f64,
    aps: Option<f64>,
    crit: Option<f64>,
}

pub(crate) fn average_damage(raw: &str) -> f64 {
    static DAMAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"([0-9]+)\s*[-–—]\s*([0-9]+)").unwrap());
    DAMAGE
        .captures_iter(raw)
        .filter_map(|m| {
            let a = m[1].parse::<u32>().ok()?;
            let b = m[2].parse::<u32>().ok()?;
            Some((a as f64 + b as f64) / 2.)
        })
        .sum::<f64>()
}

impl Weapon {
    fn property(&mut self, labels: &Labels, key: &str, raw: &str) {
        if key == labels.aps {
            self.aps = values(raw).first().copied();
        } else if key == labels.crit {
            self.crit = values(raw).first().copied();
        } else if key == labels.physical {
            self.physical = average_damage(raw);
        } else if labels.elemental.iter().any(|label| key == label) {
            self.elemental += average_damage(raw);
        } else if key == labels.chaos {
            self.chaos = average_damage(raw);
        }
    }

    fn details(&self, out: &mut Vec<Stat>) {
        let Some(speed) = self.aps else { return };
        for (id, label, value) in [
            (
                "equipment_filters.dps",
                "DPS",
                (self.physical + self.elemental + self.chaos) * speed,
            ),
            (
                "equipment_filters.pdps",
                "Физический DPS",
                self.physical * speed,
            ),
            (
                "equipment_filters.edps",
                "Стихийный DPS",
                self.elemental * speed,
            ),
            (
                "equipment_filters.crit",
                "Шанс критического удара",
                self.crit.unwrap_or_default(),
            ),
            ("equipment_filters.aps", "Атак в секунду", speed),
        ] {
            if value > 0. {
                let value = (value * 100.).round() / 100.;
                let text = match id {
                    "equipment_filters.crit" => format!("{value:.2}%"),
                    "equipment_filters.aps" => format!("{value:.2}"),
                    _ => value.to_string(),
                };
                out.push(Stat::new(&format!("{label}: {text}"), id, Some(value), 0));
            }
        }
    }
}

fn modifier_kind(header: &str, labels: &Labels) -> &'static str {
    if header.contains(&labels.fractured) {
        return "fractured";
    }
    if header.contains(&labels.desecrated) {
        return "desecrated";
    }
    if header.contains(&labels.crafted) {
        return "crafted";
    }
    if header.contains(&labels.implicit) {
        return "implicit";
    }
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

fn modifier(
    line: &str,
    dict: &Dictionary,
    category: Option<&str>,
    header_kind: &str,
) -> Option<Stat> {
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
    // The trade API expresses reduced requirements as negative "increased".
    // Keep positive numbers on screen; reverse the bounds when sending them.
    let key = match template.as_ref() {
        "#% reduced Attribute Requirements" => "#% increased Attribute Requirements",
        "#% уменьшение требований к характеристикам" => {
            "#% увеличение требований к характеристикам"
        }
        template => template,
    };
    let choices = dict.1.get(key).or_else(|| dict.1.get(text))?;
    // On gloves attack speed and accuracy are global. Only weapons roll the
    // corresponding local modifiers; armour's own defence rolls are local.
    let weapon_stat = choices
        .iter()
        .any(|t| t.0.ends_with(".stat_210067635") || t.0.ends_with(".stat_691932474"));
    let prefer_local = category.is_some_and(|c| {
        if weapon_stat {
            c.starts_with("weapon.")
        } else {
            c.starts_with("armour.") && c != "armour.quiver"
        }
    });
    let Template(id, weight, local) = choices
        .iter()
        .filter(|t| t.0.split_once('.').is_some_and(|(k, _)| k == kind))
        .max_by_key(|t| t.2 == prefer_local)?;
    let value = roll(text);
    let priority = if kind == "implicit" || kind == "rune" {
        0
    } else if *local && *weight == 65 {
        // Prefer elemental resistances to a tied local defence roll.
        60
    } else {
        *weight
    };
    let mut stat = Stat::new(text, id, value, priority);
    stat.inverted = key != template;
    // Implicits, runes and enchants are separate Trade filters, even if
    // their descriptions happen to match an explicit modifier.
    if let Some(source) = ModSource::from_domain(kind)
        && let Some((_, suffix)) = id.split_once('.')
        && let Some(explicit) = choices
            .iter()
            .find(|t| t.0.strip_prefix("explicit.") == Some(suffix))
    {
        stat.special = Some((source, explicit.0.clone()));
    } else if kind != "explicit" {
        stat.label = format!("{text} ({kind})");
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
        let body = &lines[end + 1..];
        let gear = matches!(rarity, "Rare" | "Magic" | "Normal" | "Unique");
        let mut category = entry.and_then(|e| e.3.clone());
        if gear && category.is_none() {
            category = lines[..index]
                .iter()
                .chain(body.iter().take(2))
                .find_map(|line| weapon_class(line))
                .map(str::to_owned);
            if category.is_none() && entry.is_some_and(|e| e.1.ends_with(" Sceptre")) {
                category = Some("weapon.sceptre".into());
            }
        }
        let mut item = Item {
            language,
            title: title.into(),
            rarity: rarity.into(),
            base: entry.map(|e| e.1.as_str()).unwrap_or(base).into(),
            category,
            unique: is_unique.then(|| entry.map(|e| e.0.as_str()).unwrap_or(title).into()),
            scout: if unidentified || matches!(rarity, "Magic" | "Rare") {
                None
            } else {
                entry.and_then(|e| e.2)
            },
            corrupted: body.contains(&labels.corrupted.as_str())
                || body.contains(&labels.twice_corrupted.as_str()),
            pricing: Pricing::Quick,
            craftable: false,
            affixes: 0,
            stats: vec![],
            details: vec![],
            unmatched: vec![],
            original: input.trim().into(),
        };
        // Currency descriptions describe effects on other items, not rolls.
        if item.exchange_id().is_some() {
            return Ok(item);
        }
        let equipment = item.category.as_deref().is_some_and(|class| {
            class.starts_with("weapon.")
                || (class.starts_with("armour.") && class != "armour.quiver")
        });
        let mut kind = "explicit";
        let mut tier = None;
        let mut affix = None;
        let (mut prefixes, mut suffixes, mut ungrouped) = (0, 0, 0);
        let mut weapon = Weapon::default();
        let mut group = 0;
        let mut groups = HashMap::new();
        let mut utility = charm_effect(&item.base);
        for &raw in body {
            if raw.starts_with("--------") {
                kind = "explicit";
                tier = None;
                affix = None;
                group = 0;
                groups.clear();
                continue;
            }
            if raw.starts_with('{') {
                group += 1;
                kind = modifier_kind(raw, labels);
                affix = if raw.contains(&labels.prefix) {
                    prefixes += 1;
                    Some('P')
                } else if raw.contains(&labels.suffix) {
                    suffixes += 1;
                    Some('S')
                } else {
                    None
                };
                tier = TIER.captures(raw).and_then(|c| c[1].parse().ok());
                continue;
            }
            let cleaned = ROLL_RANGE.replace_all(raw, "$1");
            let line = cleaned.as_ref();
            if let Some((key, raw)) = property(line) {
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
                    SOCKETS
                } else if gear && key == labels.spirit {
                    SPIRIT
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
                    if equipment
                        && group == 0
                        && let Some(skill) = granted_skill(key, raw, dict)
                    {
                        if !item.details.iter().any(|s| s.id == skill.id) {
                            item.details.push(skill);
                        }
                    } else if gear {
                        weapon.property(labels, key, raw);
                    }
                    continue;
                };
                let value = if field == SOCKETS {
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
            if let Some(mut stat) = modifier(line, dict, item.category.as_deref(), kind) {
                if affix.is_none() && utility == Some(stat.id.as_str()) {
                    utility = None;
                    continue;
                }
                // The explicit roll on Rite of Passage identifies the spirit
                // by Trade ID and its duration by value, in every language.
                if item.unique.as_deref() == Some("Rite of Passage")
                    && stat.id.starts_with("explicit.")
                    && stat.value.is_some()
                {
                    stat.priority = 100;
                }
                stat.tier = tier;
                stat.affix = affix;
                if affix.is_none()
                    && stat.id.split_once('.').is_some_and(|(domain, _)| {
                        matches!(domain, "explicit" | "fractured" | "crafted" | "desecrated")
                    })
                {
                    ungrouped += 1;
                }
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
                if affix.is_none() {
                    ungrouped += 1;
                }
                item.unmatched.push(line.into());
            }
        }
        weapon.details(&mut item.details);
        let equipment_base = item.is_equipment();
        item.affixes = prefixes + suffixes + ungrouped;
        item.craftable = matches!(rarity, "Normal" | "Magic" | "Rare")
            && !item.corrupted
            && !unidentified
            && !body.contains(&labels.mirrored.as_str())
            && !body.contains(&"Sanctified")
            && item.details.iter().any(|d| d.id == ILVL)
            && (equipment_base
                || weapon.aps.is_some()
                || item.category.as_deref() == Some("jewel")
                || item.stats.iter().any(|s| s.id.starts_with("fractured.")));
        // Only advanced descriptions distinguish affixes from their multiple lines.
        if item.craftable && equipment_base && ungrouped == 0 && prefixes + suffixes > 0 {
            let capacity = if rarity == "Rare" { 3 } else { 1 };
            for (id, label, count) in [
                (EMPTY_PREFIX, "Свободные префиксы", prefixes),
                (EMPTY_SUFFIX, "Свободные суффиксы", suffixes),
            ] {
                if count < capacity {
                    let free = capacity - count;
                    item.details.push(Stat::new(
                        &format!("{label}: {free}"),
                        id,
                        Some(free as f64),
                        0,
                    ));
                }
            }
        }
        // The game omits the Quality line on unmodified items. Still offer
        // the search control for bases that can be improved.
        let can_improve = equipment
            || weapon.aps.is_some()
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
        for (id, suffix) in [
            (TOTAL_ATTRIBUTES, " total to Attributes"),
            (TOTAL_RES, "% total Elemental Resistance"),
        ] {
            let total: f64 = item
                .stats
                .iter()
                .filter_map(|stat| {
                    let (group, count) = total_contribution(&stat.id)?;
                    (group == id).then_some(stat.value? * f64::from(count))
                })
                .sum();
            if total > 0. {
                item.details
                    .push(Stat::new(&format!("+{total}{suffix}"), id, Some(total), 0));
            }
        }
        item.details.sort_by_key(|s| match s.id.as_str() {
            ILVL => 0,
            "req_filters.lvl" => 1,
            QUALITY => 2,
            SPIRIT => 4,
            _ if s.is_skill() => 5,
            _ => 3,
        });
        item.select_best();
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dps_uses_displayed_damage_ranges_and_decimal_attack_speed() {
        let item = Parser::default()
            .parse(
                "Редкость: Редкий\nКлинок\nМеч\n--------\nФизический урон: 90-110\n\
             Урон от стихий: 2-4, 10-20, 1-3\nУрон хаосом: 10-30\n\
             Атак в секунду: 1,25 (augmented)\nШанс крит. попадания: 7,5%",
            )
            .unwrap();
        let value = |key| {
            item.details
                .iter()
                .find(|s| s.id == key)
                .and_then(|s| s.value)
        };
        assert_eq!(value("equipment_filters.pdps"), Some(125.));
        assert_eq!(value("equipment_filters.edps"), Some(25.));
        assert_eq!(value("equipment_filters.dps"), Some(175.));
        assert_eq!(value("equipment_filters.crit"), Some(7.5));
        assert_eq!(value("equipment_filters.aps"), Some(1.25));
    }

    #[test]
    fn plain_fractured_text_does_not_invent_open_affix_slots() {
        let mut parser = Parser::default();
        let raw = "Rarity: Rare\nGhoul Beak\nGreatsword\n--------\nTwo Hand Sword\nItem Level: 81\n--------\n\
            +5 to Level of all Melee Skills (fractured)\n35% reduced Attribute Requirements\n--------\nFractured Item";
        let sword = parser.parse(raw).unwrap();
        assert_eq!(sword.pricing, Pricing::Craft);
        assert_eq!(sword.stats[0].trade_id(), "fractured.stat_9187492");
        assert!(!sword.details.iter().any(|d| d.id.starts_with("pseudo.")));
        for condition in ["Corrupted", "Mirrored", "Sanctified"] {
            let locked = parser
                .parse(&format!("{raw}\n--------\n{condition}"))
                .unwrap();
            assert!(!locked.can_craft());
            assert_eq!(locked.pricing, Pricing::Quick);
            assert_eq!(locked.stats[0].trade_id(), "explicit.stat_9187492");
        }
    }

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
        assert_eq!(item.details.len(), 5);
        let total = item
            .details
            .iter()
            .find(|s| s.id == TOTAL_ATTRIBUTES)
            .unwrap();
        assert_eq!(total.min, Some(35.));
        assert!(!total.selected);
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
        assert_eq!(item.stats[2].trade_id(), "explicit.stat_3299347043");
        assert_eq!(item.stats[2].source(), Some(ModSource::Desecrated));
        assert_eq!(item.stats[2].min, Some(157.));
        assert_eq!(item.stats[3].id, "crafted.stat_3917489142");
        assert_eq!(item.stats[3].trade_id(), "explicit.stat_3917489142");
        assert_eq!(item.stats[3].source(), Some(ModSource::Crafted));
        assert_eq!(item.stats[0].trade_id(), "implicit.stat_3917489142");
        assert_eq!(item.stats[0].source(), None);
        assert_eq!(item.stats[4].id, "explicit.stat_4220027924");
        assert_eq!(
            ROLL_RANGE.replace_all("1.5(1.0-2.0)% (implicit)", "$1"),
            "1.5% (implicit)"
        );
    }

    #[test]
    fn special_affixes_are_recognized_from_localized_headers_and_plain_text() {
        let mut parser = Parser::default();
        let mut item = parser
            .parse(
                "Редкость: Редкий\nПерчатки\n--------\n\
            { Очернённое Суффикс (Уровень: 1) }\n18% повышение редкости найденных предметов\n\
            { Ремесленное Префикс (Уровень: 2) }\n+145 к максимуму здоровья",
            )
            .unwrap();
        assert_eq!(item.stats[0].source(), Some(ModSource::Desecrated));
        assert_eq!(item.stats[0].trade_id(), "explicit.stat_3917489142");
        assert_eq!(item.stats[1].source(), Some(ModSource::Crafted));
        item.stats[1].exact_source = true;
        assert_eq!(item.stats[1].trade_id(), "crafted.stat_3299347043");
        let item = parser
            .parse(
                "Rarity: Rare\nVaal Mitts\n--------\n\
            +185 to Armour (desecrated)\n+145 to maximum Life (crafted)\n\
            +34% to Lightning Resistance (fractured)\n+12% to Lightning Resistance (rune)",
            )
            .unwrap();
        assert_eq!(item.stats[0].id, "desecrated.stat_3484657501");
        assert_eq!(item.stats[0].trade_id(), "explicit.stat_3484657501");
        assert_eq!(item.stats[0].label, "+185 to Armour");
        assert_eq!(item.stats[1].trade_id(), "explicit.stat_3299347043");
        assert_eq!(item.stats[2].trade_id(), "explicit.stat_1671376347");
        assert_eq!(item.stats[3].trade_id(), "rune.stat_1671376347");
    }

    #[test]
    fn elemental_total_excludes_chaos_and_maximum_resistance() {
        let mut parser = Parser::default();
        let mut item = parser.parse("Rarity: Rare\nGold Ring\n--------\n+5% to all Elemental Resistances (implicit)\n+8% to Fire and Cold Resistances\n+10% to Lightning and Chaos Resistances\n+30% to Chaos Resistance\n+2% to Maximum Cold Resistance").unwrap();
        assert!(item.unmatched.is_empty());
        item.select_total(TOTAL_RES, true);
        let total = item.details.iter().find(|s| s.id == TOTAL_RES).unwrap();
        assert_eq!(total.label, "+41% total Elemental Resistance");
        assert_eq!(total.min, Some(41.));
        assert!(item.stats[3].selected);
        let chaos = parser
            .parse("Rarity: Rare\nGold Ring\n--------\n+30% to Chaos Resistance")
            .unwrap();
        assert!(!chaos.details.iter().any(Stat::is_total));
    }

    #[test]
    fn attribute_total_counts_flat_bonuses_once_for_each_affected_attribute() {
        let mut parser = Parser::default();
        for (text, expected) in [
            (
                "Rarity: Rare\nGold Ring\n--------\n+10 to all Attributes (implicit)\n\
             +4 to Strength and Dexterity (desecrated)\n+12 to Intelligence (fractured)\n\
             +6 to Strength (rune)\n35% reduced Attribute Requirements",
                Some(56.),
            ),
            (
                "Редкость: Редкий\nПерчатки\n--------\n+12 к ловкости\n+10 к силе и интеллекту\n\
             +5 ко всем характеристикам",
                Some(47.),
            ),
            (
                "Rarity: Rare\nGold Ring\n--------\n+11 to Dexterity and Intelligence\n\
             +8 to all Attributes (crafted)",
                Some(46.),
            ),
            (
                "Rarity: Rare\nGold Ring\n--------\nRequires: Level 45, 80 Dex\n\
             35% reduced Attribute Requirements\n+1 to all Attributes per Level",
                None,
            ),
        ] {
            let item = parser.parse(text).unwrap();
            assert_eq!(
                item.details
                    .iter()
                    .find(|s| s.id == TOTAL_ATTRIBUTES)
                    .and_then(|s| s.value),
                expected,
                "{text}"
            );
        }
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
    fn charm_effects_are_excluded_from_modifiers_and_resistance_totals() {
        let mut parser = Parser::default();
        for (base, effect) in [
            ("Golden Charm", "15% increased Rarity of Items found"),
            ("Ruby Charm", "+25% to Fire Resistance"),
            ("Sapphire Charm", "+25% to Cold Resistance"),
            ("Topaz Charm", "+25% to Lightning Resistance"),
            ("Amethyst Charm", "+18% to Chaos Resistance"),
        ] {
            let text = format!(
                "Rarity: Magic\n{base}\n--------\n{effect}\n--------\nGains 0.15 Charges per Second"
            );
            let item = parser.parse(&text).unwrap();
            assert_eq!(item.stats.len(), 1, "{base}");
            assert_eq!(item.stats[0].id, "explicit.stat_1873752457");
            assert!(!item.details.iter().any(Stat::is_total));
        }
        let gloves = parser
            .parse(
                "Rarity: Rare\nMassive Mitts\n--------\n\
                 15% increased Rarity of Items found\n+25% to Fire Resistance",
            )
            .unwrap();
        assert_eq!(gloves.selected_modifiers().len(), 2);
        assert!(
            gloves
                .details
                .iter()
                .any(|d| d.id == TOTAL_RES && d.value == Some(25.))
        );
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
