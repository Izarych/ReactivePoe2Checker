//! Daily data updates are independent of application releases. Build an inactive
//! snapshot first; the only commit point is replacing the small `current` file.
use super::{Index, TABLES, ratings::Guide, read_index};
use chrono::{DateTime, Utc};
use flate2::{Compression, write::GzEncoder};
use reqwest::blocking::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

mod pack;

const MANIFEST: &str =
    "https://raw.githubusercontent.com/rheinze08/StashSage/main/docs/update-manifest.json";
const RELEASES: &str = "https://github.com/rheinze08/StashSage/releases/download/";
const DAY: Duration = Duration::from_secs(24 * 3600);
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct Watcher {
    league: mpsc::Sender<String>,
    pub ready: mpsc::Receiver<String>,
}

impl Watcher {
    pub(super) fn start(root: PathBuf, mut selected: String, ctx: eframe::egui::Context) -> Self {
        let (league, changes) = mpsc::channel();
        let (notify, ready) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let mut wait = DAY;
                if !selected.is_empty() && root.join("index.json").is_file() {
                    let dir = cache(&root, &selected);
                    wait = remaining(&dir);
                    if wait.is_zero() {
                        if let Ok(updated) = check(&root, &selected)
                            && updated
                        {
                            let _ = notify.send(selected.clone());
                            ctx.request_repaint();
                        }
                        wait = DAY;
                    }
                }
                // No frame timer or Windows message loop is needed in the tray.
                match changes.recv_timeout(wait) {
                    Ok(name) => selected = changes.try_iter().last().unwrap_or(name),
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        });
        Self { league, ready }
    }

    pub fn select(&self, name: &str) {
        let _ = self.league.send(name.to_owned());
    }
}

fn cache(root: &Path, league: &str) -> PathBuf {
    root.join("cache")
        .join(hex(&Sha256::digest(league.as_bytes())))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(s, "{b:02x}").unwrap();
    }
    s
}

fn remaining(dir: &Path) -> Duration {
    fs::metadata(dir.join("checked"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map(|age| DAY.saturating_sub(age))
        .unwrap_or_default()
}

pub(super) fn current(root: &Path, league: &str) -> (PathBuf, Option<Index>) {
    let bundled = read_index(root);
    let dir = cache(root, league);
    if let Ok(slot) = fs::read_to_string(dir.join("current"))
        && matches!(slot.as_str(), "a" | "b")
        && let path = dir.join(slot)
        && let Some(mut index) = read_index(&path)
        && index.league == league
        && bundled
            .as_ref()
            .is_none_or(|b| b.league != league || index.trained_at >= b.trained_at)
        && TABLES
            .iter()
            .all(|t| path.join(format!("{t}.gz")).is_file())
    {
        // A cache built by an earlier release may lack the rate metadata.
        if index.divine_rates.is_empty()
            && let Some(base) = bundled
            && base.league == league
            && base.pack == index.pack
        {
            index.divine_rates = base.divine_rates;
        }
        return (path, Some(index));
    }
    (root.to_owned(), bundled)
}

#[derive(Deserialize)]
struct Manifest {
    schema_version: u32,
    mobile_pack: Asset,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    #[serde(default)]
    path: String,
    url: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize, PartialEq)]
struct League {
    schema_version: u32,
    id: String,
    league: String,
    trained_at: DateTime<Utc>,
}

impl Asset {
    fn download(&self, client: &Client, max: u64, dest: impl Write) -> Result<()> {
        if !(1..=max).contains(&self.size) || !self.url.starts_with(RELEASES) {
            return Err("Unexpected StashSage asset".into());
        }
        self.verify(client.get(&self.url).send()?.error_for_status()?, dest)
    }

    fn verify(&self, source: impl Read, mut dest: impl Write) -> Result<()> {
        let mut source = source.take(self.size + 1);
        let mut digest = Sha256::new();
        let mut buf = [0; 32768];
        let mut size = 0;
        loop {
            let n = source.read(&mut buf)?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
            dest.write_all(&buf[..n])?;
            size += n as u64;
        }
        if size != self.size || hex(&digest.finalize()) != self.sha256 {
            return Err("StashSage checksum or size mismatch".into());
        }
        Ok(())
    }
}

fn check(root: &Path, league: &str) -> Result<bool> {
    let dir = cache(root, league);
    fs::create_dir_all(&dir)?;
    let client = Client::builder()
        .user_agent(concat!("ReactivePoe2Checker/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(10))
        .build()?;
    let response = client
        .get(MANIFEST)
        .timeout(Duration::from_secs(20))
        .send()?
        .error_for_status()?;
    let manifest: Manifest = serde_json::from_reader(response.take(1 << 20))?;
    let changed = refresh(&client, &manifest, root, league)?;
    let _ = fs::write(dir.join("checked"), []);
    Ok(changed)
}

fn refresh(client: &Client, manifest: &Manifest, root: &Path, league: &str) -> Result<bool> {
    if manifest.schema_version != 1 {
        return Err("Unsupported update manifest".into());
    }
    let id = league.to_ascii_lowercase().replace(' ', "-");
    let find = |name: &str| manifest.assets.iter().find(|a| a.path == name);
    let Some(metadata) = find(&format!("{id}/model_set.json")) else {
        return Ok(false);
    };
    let [first, second] = TABLES.map(|key| find(&format!("{id}/super_models/{key}.json")));
    let assets = [
        first.ok_or("Missing importance data")?,
        second.ok_or("Missing affix catalog")?,
    ];
    let tables = assets.map(|a| a.sha256.clone());
    let pack = &manifest.mobile_pack;
    let (active, index) = current(root, league);
    let previous = index.filter(|i| i.league == league);
    if previous
        .as_ref()
        .is_some_and(|p| p.pack == pack.sha256 && p.tables == tables)
    {
        return Ok(false);
    }
    let mut bytes = vec![];
    metadata.download(client, 16384, &mut bytes)?;
    let set: League = serde_json::from_slice(&bytes)?;
    if set.schema_version != 1
        || set.id != id
        || set.league != league
        || previous
            .as_ref()
            .is_some_and(|i| set.trained_at < i.trained_at)
    {
        return Ok(false);
    }
    let mut next = read_index(root).ok_or("Missing base item dictionary")?;
    next.league = league.into();
    next.trained_at = set.trained_at;
    next.date = set.trained_at.date_naive().to_string();
    next.pack = pack.sha256.clone();
    next.tables = tables;
    let dir = cache(root, league);
    publish(&dir, &active, |stage| {
        for (i, asset) in assets.iter().enumerate() {
            let name = format!("{}.gz", TABLES[i]);
            if previous
                .as_ref()
                .is_some_and(|p| p.tables[i] == asset.sha256)
            {
                fs::copy(active.join(&name), stage.join(name))?;
            } else {
                let mut out =
                    GzEncoder::new(File::create_new(stage.join(name))?, Compression::fast());
                asset.download(client, 8 << 20, &mut out)?;
                out.finish()?;
            }
        }
        let guide = Guide::load(stage)?;
        if let Some(previous) = previous
            .as_ref()
            .filter(|p| p.pack == pack.sha256 && p.trained_at == set.trained_at)
        {
            // Only the feature tables changed; keep the existing price rows.
            next.divine_rates.clone_from(&previous.divine_rates);
            for entry in fs::read_dir(&active)? {
                let path = entry?.path();
                if path.extension().is_some_and(|e| e == "gz")
                    && let Some(key) = path.file_stem().and_then(|s| s.to_str())
                    && !TABLES.contains(&key)
                {
                    if !guide.covers(key) {
                        return Err("Incomplete importance data".into());
                    }
                    fs::copy(&path, stage.join(format!("{key}.gz")))?;
                }
            }
        } else {
            let archive = stage.join("pack.zip");
            pack.download(client, 96 << 20, File::create_new(&archive)?)?;
            next.divine_rates = pack::convert(&archive, &set, &guide, stage)?;
            fs::remove_file(archive)?;
        }
        let categories: std::collections::HashSet<_> = fs::read_dir(stage)?
            .filter_map(|entry| {
                entry
                    .ok()?
                    .file_name()
                    .to_str()?
                    .strip_suffix(".gz")
                    .map(str::to_owned)
            })
            .collect();
        next.bases.retain(|_, key| categories.contains(key));
        if next.bases.is_empty()
            || previous
                .as_ref()
                .is_some_and(|p| p.bases.values().any(|key| !categories.contains(key)))
        {
            return Err("No compatible categories".into());
        }
        fs::write(stage.join("index.json"), serde_json::to_vec(&next)?)?;
        Ok(())
    })?;
    Ok(true)
}

fn publish(dir: &Path, active: &Path, prepare: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let slot = if active == dir.join("a") { "b" } else { "a" };
    let stage = dir.join(slot);
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir(&stage)?;
    let result = prepare(&stage).and_then(|()| {
        let tmp = dir.join("current.tmp");
        fs::write(&tmp, slot)?;
        fs::rename(tmp, dir.join("current"))?;
        Ok(())
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        item::{Badge, Parser},
        market::Market,
    };

    #[test]
    fn verifies_size_and_checksum() {
        let asset = Asset {
            path: String::new(),
            url: String::new(),
            size: 3,
            sha256: hex(&Sha256::digest(b"abc")),
        };
        assert!(asset.verify(&b"abc"[..], Vec::new()).is_ok());
        for bytes in [&b"ab"[..], b"abcx", b"abd"] {
            assert!(asset.verify(bytes, Vec::new()).is_err());
        }
    }

    #[test]
    fn daily_check_survives_restarts_and_is_scoped_to_league() {
        let root = tempfile::tempdir().unwrap();
        let dir = cache(root.path(), "One");
        fs::create_dir_all(&dir).unwrap();
        assert!(remaining(&dir).is_zero());
        let marker = File::create(dir.join("checked")).unwrap();
        assert!(remaining(&dir) > DAY - Duration::from_secs(5));
        assert!(remaining(&cache(root.path(), "Two")).is_zero());
        marker
            .set_modified(std::time::SystemTime::now() - DAY)
            .unwrap();
        assert!(remaining(&dir).is_zero());
    }

    #[test]
    fn failed_refresh_cannot_replace_the_active_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let dir = cache(root.path(), "One");
        fs::create_dir_all(&dir).unwrap();
        let stage = |path: &Path| -> Result<()> {
            for name in TABLES {
                fs::write(path.join(format!("{name}.gz")), [])?;
            }
            fs::write(
                path.join("index.json"),
                r#"{"league":"One","date":"2026-01-02","trained_at":"2026-01-02T00:00:00Z","pack":"x","tables":["a","b"],"bases":{}}"#,
            )?;
            Ok(())
        };
        publish(&dir, root.path(), stage).unwrap();
        let active = current(root.path(), "One").0;
        assert_eq!(active, dir.join("a"));
        assert!(current(root.path(), "Two").1.is_none());
        assert!(
            publish(&dir, &active, |path| {
                stage(path)?;
                Err("invalid data".into())
            })
            .is_err()
        );
        assert_eq!(current(root.path(), "One").0, active);
        assert!(!dir.join("b").exists());
        publish(&dir, &active, stage).unwrap();
        assert_eq!(current(root.path(), "One").0, dir.join("b"));
        fs::write(
            root.path().join("index.json"),
            fs::read_to_string(active.join("index.json"))
                .unwrap()
                .replace("2026", "2027"),
        )
        .unwrap();
        assert_eq!(current(root.path(), "One").0, root.path());
    }

    #[test]
    #[ignore = "downloads the complete StashSage dataset for the bundled league"]
    fn live_market_refresh() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut market = Market::new();
        let mut old = market.index.take().ok_or("missing bundled snapshot")?;
        let league = old.league.clone();
        old.trained_at = DateTime::UNIX_EPOCH;
        old.tables = Default::default();
        old.pack.clear();
        old.divine_rates.clear();
        fs::write(root.path().join("index.json"), serde_json::to_vec(&old)?)?;
        market.root = root.path().to_owned();
        market.select(&league);
        let mut item = Parser::default().parse(
            "Rarity: Rare\nBurnished Gauntlets\n--------\n+2 to Level of all Melee Skills",
        )?;
        assert!(market.estimate(&league, &item).is_err());
        assert!(check(root.path(), &league)?);
        market.select(&league);
        market.rate(&league, &mut item);
        let q = market.estimate(&league, &item)?;
        assert!(q.median > 0.);
        assert!(q.divine_rate.is_some_and(|rate| rate > 0.));
        assert_eq!(item.stats[0].rating.unwrap().badge, Badge::Diamond);
        assert!(!check(root.path(), &league)?);
        assert!(!remaining(&cache(root.path(), &league)).is_zero());
        println!(
            "{}: {} observations, {} ex; second check skipped download",
            q.date,
            q.prices.len(),
            q.median
        );
        Ok(())
    }
}
