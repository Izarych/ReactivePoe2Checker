use crate::platform::{Action, Window};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const REPO: &str = "Izarych/ReactivePoe2Checker";
const INSTALLER: &str = "ReactivePoe2Checker-Setup.exe";
const PENDING: &str = ".reactive-setup.exe";
const MAX_SIZE: u64 = 96 << 20;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    size: u64,
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Debug)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    url: String,
    digest: [u8; 32],
    size: u64,
}

impl Metadata {
    fn stable_version(&self) -> Option<Version> {
        if self.draft || self.prerelease {
            return None;
        }
        let version = Version::parse(self.tag_name.strip_prefix('v')?).ok()?;
        (version.pre.is_empty() && version.build.is_empty()).then_some(version)
    }

    fn installer(self, version: Version) -> Result<Release, String> {
        let asset = self
            .assets
            .into_iter()
            .find(|a| a.name == INSTALLER && (1..=MAX_SIZE).contains(&a.size))
            .ok_or("Установщик для Windows ещё не опубликован")?;
        let hex = asset
            .digest
            .as_deref()
            .and_then(|s| s.strip_prefix("sha256:"))
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("GitHub не предоставил SHA-256 установщика")?;
        let digest =
            std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap());
        Ok(Release {
            url: format!("https://github.com/{REPO}/releases/download/v{version}/{INSTALLER}"),
            version,
            digest,
            size: asset.size,
            notes: self.body.unwrap_or_default(),
        })
    }
}

// Choose by version, independently of publication order or GitHub's Latest badge.
// Validate the winning release only: missing assets must never select an older build.
fn newest(releases: Vec<Metadata>, current: &str) -> Result<Option<Release>, String> {
    let current = Version::parse(current).expect("Cargo package version");
    releases
        .into_iter()
        .filter_map(|release| Some((release.stable_version()?, release)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .filter(|(version, _)| *version > current)
        .map(|(version, release)| release.installer(version))
        .transpose()
}

fn client(timeout: u64) -> reqwest::Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("ReactivePoe2Checker/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout(Duration::from_secs(timeout))
        .build()
}

fn releases() -> reqwest::Result<Vec<Metadata>> {
    let client = client(10)?;
    let mut releases = Vec::new();
    let mut page = 1;
    loop {
        let response = client
            .get(format!("https://api.github.com/repos/{REPO}/releases"))
            .query(&[("per_page", 100), ("page", page)])
            .header(reqwest::header::CACHE_CONTROL, "no-cache")
            .send()?
            .error_for_status()?;
        let more = response
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|links| links.contains("rel=\"next\""));
        releases.extend(response.json::<Vec<Metadata>>()?);
        if !more {
            return Ok(releases);
        }
        page += 1;
    }
}

fn latest(current: &str) -> Result<Option<Release>, String> {
    let releases = releases().map_err(|_| "Не удалось проверить обновления")?;
    newest(releases, current)
}

pub fn check(window: Window, notify: bool) {
    std::thread::spawn(move || {
        window.send(Action::Checked {
            result: latest(VERSION),
            notify,
        })
    });
}

pub fn download_latest(window: Window, offered: Version) {
    std::thread::spawn(move || {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| prepare_latest(VERSION, &offered, &exe.with_file_name(PENDING)));
        window.send(Action::Downloaded(result));
    });
}

fn prepare_latest(current: &str, offered: &Version, path: &Path) -> Result<Prepared, String> {
    // The settings window can stay open across several releases. Recheck before
    // downloading and never silently install an older version than advertised.
    let release = latest(current)?
        .filter(|release| release.version >= *offered)
        .ok_or("Версия больше недоступна. Повторите проверку обновлений.")?;
    let response = client(120)
        .and_then(|c| c.get(&release.url).send())
        .and_then(|r| r.error_for_status())
        .map_err(|_| "Не удалось скачать обновление")?;
    stage(response, &release, path).map_err(|e| e.to_string())
}

// Keep a read-only handle denying replacement or modification from the start
// of verification until Windows has opened the installer for execution.
pub struct Prepared {
    path: PathBuf,
    _lock: File,
}

fn stage(source: impl Read, release: &Release, path: &Path) -> io::Result<Prepared> {
    let mut file = File::create_new(path)?;
    let result = (|| {
        let written = io::copy(&mut source.take(release.size + 1), &mut file)?;
        drop(file);
        if written != release.size {
            return Err(io::Error::other("Размер установщика не совпадает"));
        }
        let mut locked = OpenOptions::new().read(true).share_mode(1).open(path)?;
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 32768];
        loop {
            let n = locked.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        if hash.finalize().as_slice() != release.digest {
            return Err(io::Error::other("Установщик не прошёл проверку SHA-256"));
        }
        Ok(Prepared {
            path: path.to_owned(),
            _lock: locked,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

impl Prepared {
    pub fn install(self) -> io::Result<()> {
        let mut directory = std::ffi::OsString::from("/DIR=");
        directory.push(self.path.parent().unwrap());
        let result = Command::new(&self.path)
            .args(["/UPDATE=1", "/SILENT", "/SP-", "/NORESTART"])
            .arg(directory)
            .spawn();
        drop(self._lock);
        if let Err(e) = result {
            let _ = fs::remove_file(self.path);
            return Err(e);
        }
        Ok(())
    }
}

// The installer may still be closing when it relaunches the application.
pub fn cleanup(updated: bool) {
    if let Ok(exe) = std::env::current_exe() {
        let path = exe.with_file_name(PENDING);
        if fs::remove_file(&path).is_err_and(|e| e.kind() != io::ErrorKind::NotFound) && updated {
            std::thread::spawn(move || {
                for _ in 0..20 {
                    std::thread::sleep(Duration::from_millis(250));
                    if fs::remove_file(&path).is_ok() {
                        break;
                    }
                }
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn metadata(tag: &str) -> Metadata {
        Metadata {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            body: Some(format!("Notes for {tag}")),
            assets: vec![Asset {
                name: INSTALLER.into(),
                digest: Some(format!("sha256:{}", "ab".repeat(32))),
                size: 12,
            }],
        }
    }

    pub(crate) fn release(tag: &str) -> Release {
        newest(vec![metadata(tag)], "0.2.0").unwrap().unwrap()
    }

    #[test]
    fn skips_intermediate_versions_and_ignores_non_stable_releases() {
        let mut draft = metadata("v2.0.0");
        draft.draft = true;
        let mut preview = metadata("v1.1.0");
        preview.prerelease = true;
        let releases = vec![
            metadata("v0.3.1"),
            draft,
            metadata("v0.10.0"),
            metadata("v0.12.0-beta.1"),
            metadata("v3.0.0+build"),
            preview,
            metadata("nightly"),
            metadata("v0.9.9"),
        ];
        let release = newest(releases, "0.3.0").unwrap().unwrap();
        assert_eq!(release.version, Version::new(0, 10, 0));
        assert_eq!(release.digest, [0xab; 32]);
        assert_eq!(release.notes, "Notes for v0.10.0");
        assert!(
            release
                .url
                .ends_with("/v0.10.0/ReactivePoe2Checker-Setup.exe")
        );
        assert!(
            newest(vec![metadata("v0.10.0")], "0.10.0")
                .unwrap()
                .is_none()
        );
        assert!(
            newest(vec![metadata("v0.10.0")], "1.0.0")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn incomplete_latest_release_never_falls_back_to_an_intermediate_installer() {
        let mut meta = metadata("v0.10.0");
        meta.assets[0].digest = None;
        assert!(newest(vec![metadata("v0.9.9"), meta], "0.3.0").is_err());
        let mut meta = metadata("v0.10.0");
        meta.assets[0].name = "old.zip".into();
        assert!(newest(vec![meta, metadata("v0.9.9")], "0.3.0").is_err());
    }

    #[test]
    #[ignore = "downloads the latest public Windows installer without running it"]
    fn live_latest_installer() {
        let current = "0.2.0";
        let offered = Version::new(0, 2, 1);
        let latest = latest(current).unwrap().unwrap();
        assert!(latest.version > offered);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PENDING);
        let prepared = prepare_latest(current, &offered, &path).unwrap();
        let bytes = fs::read(&prepared.path).unwrap();
        assert!(bytes.starts_with(b"MZ"));
        assert_eq!(bytes.len() as u64, latest.size);
        assert_eq!(Sha256::digest(&bytes).as_slice(), latest.digest);
        println!(
            "Installed: {current}, previously offered: {offered}, verified: {}",
            latest.version
        );
    }

    #[test]
    fn rejects_tampering_and_keeps_verified_installer_locked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PENDING);
        let mut release = release("v0.10.0");
        release.digest = Sha256::digest(b"test payload").into();
        for invalid in [
            b"too short".as_slice(),
            b"test payloaD",
            b"test payload plus extra",
        ] {
            assert!(stage(invalid, &release, &path).is_err());
            assert!(!path.exists());
        }
        let prepared = stage(&b"test payload"[..], &release, &path).unwrap();
        assert!(fs::write(&path, "other").is_err());
        assert!(fs::remove_file(&path).is_err());
        drop(prepared);
        assert_eq!(fs::read(path).unwrap(), b"test payload");
    }
}
