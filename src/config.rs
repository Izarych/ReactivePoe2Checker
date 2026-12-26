use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, io, path::PathBuf};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, VK_F1};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Obsidian,
    Jade,
    Amethyst,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Слева вверху",
            Self::TopRight => "Справа вверху",
            Self::BottomLeft => "Слева внизу",
            Self::BottomRight => "Справа внизу",
        }
    }

    pub fn offset(self, space_x: i32, space_y: i32) -> (i32, i32) {
        let x = if matches!(self, Self::TopRight | Self::BottomRight) {
            space_x.max(0)
        } else {
            0
        };
        let y = if matches!(self, Self::BottomLeft | Self::BottomRight) {
            space_y.max(0)
        } else {
            0
        };
        (x, y)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeMode {
    Available,
    #[default]
    InstantBuyout,
    OnlineLeague,
    InPerson,
    Any,
}

impl TradeMode {
    pub const ALL: [Self; 5] = [
        Self::Available,
        Self::InstantBuyout,
        Self::OnlineLeague,
        Self::InPerson,
        Self::Any,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Available => "Instant Buyout and In Person",
            Self::InstantBuyout => "Instant Buyout",
            Self::OnlineLeague => "In Person (Online in League)",
            Self::InPerson => "In Person (Online)",
            Self::Any => "Any",
        }
    }

    pub fn status(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::InstantBuyout => "securable",
            Self::OnlineLeague => "onlineleague",
            Self::InPerson => "online",
            Self::Any => "any",
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Currency {
    Equivalent,
    #[default]
    ExaltedDivine,
    Exalted,
    Divine,
    Chaos,
    Regal,
    Vaal,
    Alchemy,
    Augmentation,
    Transmutation,
    Annulment,
    Mirror,
}

impl Currency {
    pub const ALL: [Self; 12] = [
        Self::Equivalent,
        Self::ExaltedDivine,
        Self::Exalted,
        Self::Divine,
        Self::Chaos,
        Self::Regal,
        Self::Vaal,
        Self::Alchemy,
        Self::Augmentation,
        Self::Transmutation,
        Self::Annulment,
        Self::Mirror,
    ];

    pub fn trade(self) -> (&'static str, &'static str) {
        match self {
            Self::Equivalent => ("", "Exalted Orb Equivalent"),
            Self::ExaltedDivine => ("exalted_divine", "Exalted or Divine Orbs"),
            Self::Exalted => ("exalted", "Exalted Orb"),
            Self::Divine => ("divine", "Divine Orb"),
            Self::Chaos => ("chaos", "Chaos Orb"),
            Self::Regal => ("regal", "Regal Orb"),
            Self::Vaal => ("vaal", "Vaal Orb"),
            Self::Alchemy => ("alch", "Orb of Alchemy"),
            Self::Augmentation => ("aug", "Orb of Augmentation"),
            Self::Transmutation => ("transmute", "Orb of Transmutation"),
            Self::Annulment => ("annul", "Orb of Annulment"),
            Self::Mirror => ("mirror", "Mirror of Kalandra"),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Binding {
    pub keys: String,
    pub command: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub autostart: bool,
    pub theme: Theme,
    pub corner: Corner,
    pub currency: Currency,
    pub trade_mode: TradeMode,
    pub league: String,
    pub check: String,
    pub commands: Vec<Binding>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autostart: true,
            theme: Theme::default(),
            corner: Corner::default(),
            currency: Currency::default(),
            trade_mode: TradeMode::default(),
            league: String::new(),
            check: "Ctrl+D".into(),
            commands: [("F5", "/hideout"), ("F6", "/deaths"), ("F7", "/played")]
                .into_iter()
                .map(|(key, cmd)| Binding {
                    keys: key.into(),
                    command: cmd.into(),
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Shortcut {
    pub modifiers: u32,
    pub key: u32,
    pub label: String,
    pub command: Option<String>,
}

fn shortcut(label: &str, command: Option<String>) -> Result<Shortcut, String> {
    let invalid = || format!("Неверное сочетание: {label}. Пример: F5 или Ctrl+D");
    let mut modifiers = 0;
    let upper = label.to_ascii_uppercase();
    let mut parts = upper.split('+').map(str::trim);
    let key = parts.next_back().ok_or_else(invalid)?;
    for part in parts {
        let flag = match part {
            "CTRL" => MOD_CONTROL,
            "SHIFT" => MOD_SHIFT,
            "ALT" => MOD_ALT,
            _ => return Err(invalid()),
        };
        if modifiers & flag != 0 {
            return Err(invalid());
        }
        modifiers |= flag;
    }
    let key = if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() && modifiers != 0 {
        key.as_bytes()[0] as u32
    } else {
        let index = key
            .strip_prefix('F')
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|n| (1..=24).contains(n) && *n != 12)
            .ok_or_else(invalid)?;
        VK_F1 as u32 + index - 1
    };
    if modifiers == MOD_CONTROL && key == b'C' as u32 {
        return Err("Ctrl+C зарезервирован для копирования предмета".into());
    }
    Ok(Shortcut {
        modifiers,
        key,
        label: label.into(),
        command,
    })
}

impl Settings {
    pub fn has_league(&self) -> bool {
        !self.league.trim().is_empty()
    }

    pub fn shortcuts(&self) -> Result<Vec<Shortcut>, String> {
        let mut result = vec![shortcut(&self.check, None)?];
        for binding in &self.commands {
            let cmd = binding.command.trim();
            if !cmd.starts_with('/')
                || cmd.len() < 2
                || cmd.len() > 200
                || binding.command.chars().any(char::is_control)
            {
                return Err("Введите одну команду, начинающуюся с /".into());
            }
            result.push(shortcut(&binding.keys, Some(cmd.to_string()))?);
        }
        let mut seen = HashSet::new();
        for key in &result {
            if !seen.insert((key.modifiers, key.key)) {
                return Err(format!("Сочетание {} повторяется", key.label));
            }
        }
        Ok(result)
    }

    fn path() -> io::Result<PathBuf> {
        Ok(std::env::current_exe()?.with_file_name("settings.json"))
    }

    pub fn load() -> Result<Option<Self>, String> {
        let path = Self::path().map_err(|e| e.to_string())?;
        let content = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let settings: Self = serde_json::from_slice(&content).map_err(|e| e.to_string())?;
        settings.shortcuts()?;
        Ok(Some(settings))
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Self::path()?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_check_corner_defaults_and_round_trips() {
        let mut settings: Settings = serde_json::from_str(r#"{"league":"Standard"}"#).unwrap();
        assert_eq!(settings.corner, Corner::TopLeft);
        for (corner, expected) in
            Corner::ALL
                .into_iter()
                .zip([(0, 0), (2082, 0), (0, 756), (2082, 756)])
        {
            settings.corner = corner;
            let loaded: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(loaded.corner, corner);
            assert_eq!(corner.offset(2560 - 478, 1440 - 684), expected);
            assert_eq!(corner.offset(-10, -50), (0, 0));
        }
    }

    #[test]
    fn existing_settings_keep_hotkeys_and_get_defaults() {
        let mut settings: Settings = serde_json::from_str(r#"{"check":"Ctrl+H"}"#).unwrap();
        assert_eq!(settings.check, "Ctrl+H");
        assert!(settings.autostart);
        settings.autostart = false;
        assert!(!settings.has_league());
        settings.league = "HC Conquerors of Wraeclast".into();
        assert_eq!(settings.currency, Currency::ExaltedDivine);
        assert_eq!(settings.trade_mode, TradeMode::InstantBuyout);
        settings.trade_mode = TradeMode::InPerson;
        settings.currency = Currency::Equivalent;
        settings.theme = Theme::Amethyst;
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored.currency, Currency::Equivalent);
        assert_eq!(restored.trade_mode, TradeMode::InPerson);
        assert!(!restored.autostart);
        assert!(restored.has_league());
        assert_eq!(restored.league, "HC Conquerors of Wraeclast");
        assert!(restored.theme == Theme::Amethyst);
    }

    #[test]
    fn shortcuts_are_distinct_and_single_action() {
        let mut settings = Settings::default();
        assert_eq!(
            settings.shortcuts().unwrap()[1].command.as_deref(),
            Some("/hideout")
        );
        settings.commands[0].keys = "ctrl + d".into();
        assert!(settings.shortcuts().is_err());
        settings.commands[0].keys = "F3".into();
        settings.commands[0].command = "/hideout\n/played".into();
        assert!(settings.shortcuts().is_err());
        for bad in ["D", "Ctrl+C", "Ctrl+Ctrl+F", "F12", "F0", "A+B"] {
            assert!(shortcut(bad, None).is_err());
        }
    }
}
