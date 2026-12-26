//! Keep just the displayed rolls and Trade IDs from /fetch. In particular,
//! `extended` can contain defence/DPS extrapolated to 20% quality.
use super::{MODS, Price, clean};
use crate::item::{
    EMPTY_PREFIX, EMPTY_SUFFIX, ILVL, ModSource, QUALITY, SOCKETS, SPIRIT, Stat, average_damage,
    roll, total_contribution, values,
};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Default, Clone)]
pub struct Details {
    pub base: String,
    rolls: HashMap<String, f64>,
}

fn number(property: &Value) -> Option<f64> {
    values(property["values"][0][0].as_str()?).first().copied()
}

// One hybrid affix may supply several rows. Trade repeats its name and tier
// on each row, so count unique affixes only when the metadata is complete.
fn empty_affixes(item: &Value) -> Option<(usize, usize)> {
    let capacity: usize = match item["rarity"].as_str()? {
        "Magic" => 1,
        "Rare" => 3,
        _ => return None,
    };
    let mut prefixes = std::collections::HashSet::new();
    let mut suffixes = std::collections::HashSet::new();
    for field in [
        "explicitMods",
        "fracturedMods",
        "desecratedMods",
        "craftedMods",
    ] {
        for line in item[field].as_array().into_iter().flatten() {
            let mods = line["mods"].as_array().filter(|v| !v.is_empty())?;
            for m in mods {
                let name = m["name"].as_str().filter(|v| !v.is_empty())?;
                let tier = m["tier"].as_str()?;
                match tier.chars().next()? {
                    'P' => prefixes.insert((name, tier)),
                    'S' => suffixes.insert((name, tier)),
                    _ => return None,
                };
            }
        }
    }
    if prefixes.is_empty() && suffixes.is_empty() {
        return None;
    }
    Some((
        capacity.checked_sub(prefixes.len())?,
        capacity.checked_sub(suffixes.len())?,
    ))
}

impl Details {
    pub fn from_trade(item: &Value) -> Self {
        let mut rolls = HashMap::<String, f64>::new();
        if let Some((prefixes, suffixes)) = empty_affixes(item) {
            rolls.insert(EMPTY_PREFIX.into(), prefixes as f64);
            rolls.insert(EMPTY_SUFFIX.into(), suffixes as f64);
        }
        if let Some(sockets) = item["sockets"].as_array() {
            let count = sockets.iter().filter(|s| s["type"] == "rune").count();
            rolls.insert(SOCKETS.into(), count as f64);
        }
        let mut damage = [0.; 3];
        for field in ["properties", "requirements", "grantedSkills"] {
            for prop in item[field].as_array().into_iter().flatten() {
                let Some(v) = number(prop) else { continue };
                let key = match prop["type"].as_u64() {
                    Some(kind @ 9..=11) => {
                        for entry in prop["values"].as_array().into_iter().flatten() {
                            damage[kind as usize - 9] +=
                                average_damage(entry[0].as_str().unwrap_or_default());
                        }
                        continue;
                    }
                    Some(62) => "req_filters.lvl",
                    Some(16) => "equipment_filters.ar",
                    Some(17) => "equipment_filters.ev",
                    Some(18) => "equipment_filters.es",
                    Some(25) => SPIRIT,
                    Some(12) => "equipment_filters.crit",
                    Some(13) => "equipment_filters.aps",
                    Some(5) if item["frameType"] == 4 => "misc_filters.gem_level",
                    _ if field == "grantedSkills" => {
                        let Some(id) = prop["hash"]
                            .as_str()
                            .and_then(|s| s.strip_prefix("stat."))
                            .filter(|s| s.starts_with("skill."))
                        else {
                            continue;
                        };
                        id
                    }
                    _ => match clean(prop["name"].as_str().unwrap_or_default()).as_str() {
                        "Spirit" => SPIRIT,
                        "Waystone Tier" | "Map Tier" => "map_filters.map_tier",
                        _ => continue,
                    },
                };
                rolls.insert(key.into(), v);
            }
        }
        if let Some(speed) = rolls.get("equipment_filters.aps").copied() {
            for (key, avg) in [
                ("pdps", damage[0]),
                ("edps", damage[1]),
                ("dps", damage.iter().sum()),
            ] {
                if avg > 0. {
                    rolls.insert(
                        format!("equipment_filters.{key}"),
                        (avg * speed * 100.).round() / 100.,
                    );
                }
            }
        }
        for field in MODS {
            for m in item[field].as_array().into_iter().flatten() {
                let Some(hash) = m["hash"].as_str() else {
                    continue;
                };
                let Some((domain, code)) =
                    hash.strip_prefix("stat.").unwrap_or(hash).split_once('.')
                else {
                    continue;
                };
                let Some(text) = m["description"].as_str() else {
                    continue;
                };
                // Match the clipboard parser's average for two-number rolls.
                // Magnitudes are possible ranges, not the seller's actual roll.
                let text = clean(text);
                let Some(value) = roll(&text) else { continue };
                let value = if text.ends_with("% reduced Attribute Requirements") {
                    -value
                } else {
                    value
                };
                let domain = ["fractured", "desecrated", "crafted"]
                    .into_iter()
                    .find(|&d| m["flags"][d] == true || field.strip_suffix("Mods") == Some(d))
                    .or_else(|| m["domain"].as_str())
                    .unwrap_or(domain);
                let id = format!("{domain}.{code}");
                if let Some((total, weight)) = total_contribution(&id) {
                    *rolls.entry(total.into()).or_default() += value * f64::from(weight);
                }
                *rolls.entry(id).or_default() += value;
                if ModSource::from_domain(domain).is_some() {
                    *rolls.entry(format!("explicit.{code}")).or_default() += value;
                }
            }
        }
        Self {
            base: clean(item["baseType"].as_str().unwrap_or_default()),
            rolls,
        }
    }

    pub(super) fn dps(&self) -> Option<f64> {
        self.rolls.get("equipment_filters.dps").copied()
    }
}

impl Price {
    pub fn value(&self, stat: &Stat) -> Option<f64> {
        match stat.trade_id() {
            ILVL => self.level.map(|v| v as f64),
            QUALITY => self.quality.map(f64::from),
            "equipment_filters.dps" => self.dps,
            key => self
                .details
                .rolls
                .get(key)
                .map(|v| if stat.inverted { -*v } else { *v }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{Parser, TOTAL_ATTRIBUTES, TOTAL_RES};
    use serde_json::json;

    #[test]
    fn hybrid_affix_uses_one_slot_and_unknown_tiers_stay_unknown() {
        let mut item = json!({"rarity":"Rare","explicitMods":[
            {"mods":[{"name":"Chancellor's","tier":"P1"}]},
            {"mods":[{"name":"Chancellor's","tier":"P1"}]},
            {"mods":[{"name":"of the Hearth","tier":"S1"}]}
        ]});
        assert_eq!(empty_affixes(&item), Some((2, 2)));
        item["explicitMods"][2]["mods"] = Value::Null;
        assert_eq!(empty_affixes(&item), None);
    }

    #[test]
    fn damage_uses_actual_quality_and_all_elements() {
        let details = Details::from_trade(&json!({
            "properties":[
                {"type":9,"values":[["81-190",0]]},
                {"type":10,"values":[["29-48",4],["10-20",5]]},
                {"type":11,"values":[["2-8",6]]},
                {"type":13,"values":[["1.20",0]]}
            ],
            "extended":{"pdps":195,"dps":265.2}
        }));
        assert_eq!(details.dps(), Some(232.8));
        assert_eq!(details.rolls["equipment_filters.pdps"], 162.6);
        assert_eq!(details.rolls["equipment_filters.edps"], 64.2);
    }

    #[test]
    fn offers_compare_rolls_by_domain_and_keep_missing_values_unknown() {
        let mut item = Parser::default()
            .parse(include_str!("../../examples/vaal-mitts-desecrated.txt"))
            .unwrap();
        let price = Price {
            details: Details::from_trade(&json!({
                "properties":[{"type":16,"values":[["308",1]]}],
                "extended":{"ar":370},
                "sockets":[{"type":"rune"},{"type":"other"}],
                "explicitMods":[
                    {"hash":"stat.fractured.stat_1671376347","description":"+39% to [Lightning|Lightning] Resistance"},
                    {"hash":"stat.explicit.stat_1671376347","description":"+4% to Lightning Resistance"},
                    {"hash":"stat.explicit.stat_3299347043","description":"+152 to maximum Life","mods":[{"magnitudes":[{"min":"140","max":"159"}]}]},
                    {"hash":"stat.explicit.stat_139741","description":"12% increased [Attack] Speed"}
                ],
                "runeMods":[{"hash":"stat.rune.stat_1671376347","description":"+10% to Lightning Resistance"},
                    {"hash":"stat.rune.stat_2901986750","description":"+5% to all Elemental Resistances"}]
            })),
            ..Default::default()
        };
        let detail = |id| price.value(item.details.iter().find(|s| s.id == id).unwrap());
        assert_eq!(detail("equipment_filters.ar"), Some(308.));
        assert_eq!(detail(SOCKETS), Some(1.));
        assert_eq!(detail(TOTAL_RES), Some(68.));
        assert_eq!(detail(TOTAL_ATTRIBUTES), None);
        assert_eq!(price.value(&item.stats[2]), Some(152.));
        assert_eq!(price.value(&item.stats[4]), Some(43.));
        item.stats[4].exact_source = true;
        assert_eq!(price.value(&item.stats[4]), Some(39.));
    }
}
