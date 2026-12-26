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

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    url: String,
    digest: [u8; 32],
    size: u64,
}

impl Metadata {
    fn newer(self, current: &str) -> Result<Option<Release>, String> {
        if self.draft || self.prerelease {
            return Ok(None);
        }
        let version = self
            .tag_name
            .strip_prefix('v')
            .and_then(|v| Version::parse(v).ok())
            .ok_or("Некорректный номер версии")?;
        if !version.pre.is_empty()
            || !version.build.is_empty()
            || version <= Version::parse(current).unwrap()
        {
            return Ok(None);
        }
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
        Ok(Some(Release {
            url: format!("https://github.com/{REPO}/releases/download/v{version}/{INSTALLER}"),
            version,
            digest,
            size: asset.size,
            notes: self.body.unwrap_or_default(),
        }))
    }
}

fn client(timeout: u64) -> reqwest::Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("ReactivePoe2Checker/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout(Duration::from_secs(timeout))
        .build()
}

fn latest() -> Result<Option<Release>, String> {
    client(10)
        .and_then(|c| {
            c.get(format!(
                "https://api.github.com/repos/{REPO}/releases/latest"
            ))
            .send()
        })
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json::<Metadata>())
        .map_err(|_| "Не удалось проверить обновления")?
        .newer(VERSION)
}

pub fn check(window: Window) {
    std::thread::spawn(move || window.send(Action::Checked(latest())));
}

pub fn download(window: Window, release: Release) {
    std::thread::spawn(move || window.send(Action::Downloaded(prepare(release))));
}

fn prepare(release: Release) -> Result<Prepared, String> {
    let response = client(120)
        .and_then(|c| c.get(&release.url).send())
        .and_then(|r| r.error_for_status())
        .map_err(|_| "Не удалось скачать обновление")?;
    let path = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(PENDING);
    stage(response, &release, &path).map_err(|e| e.to_string())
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
mod tests {
    use super::*;

    fn metadata() -> Metadata {
        Metadata {
            tag_name: "v0.10.0".into(),
            draft: false,
            prerelease: false,
            body: Some("new".into()),
            assets: vec![Asset {
                name: INSTALLER.into(),
                digest: Some(format!("sha256:{}", "ab".repeat(32))),
                size: 12,
            }],
        }
    }

    #[test]
    fn only_new_stable_windows_installers_with_a_digest() {
        let release = metadata().newer("0.9.9").unwrap().unwrap();
        assert_eq!(release.digest, [0xab; 32]);
        assert_eq!(release.notes, "new");
        assert!(
            release
                .url
                .ends_with("/v0.10.0/ReactivePoe2Checker-Setup.exe")
        );
        assert!(metadata().newer("0.10.0").unwrap().is_none());
        assert!(metadata().newer("1.0.0").unwrap().is_none());
        let mut meta = metadata();
        meta.prerelease = true;
        assert!(meta.newer("0.1.0").unwrap().is_none());
        let mut meta = metadata();
        meta.assets[0].digest = None;
        assert!(meta.newer("0.1.0").is_err());
        let mut meta = metadata();
        meta.assets[0].name = "old.zip".into();
        assert!(meta.newer("0.1.0").is_err());
    }

    #[test]
    fn rejects_tampering_and_keeps_verified_installer_locked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PENDING);
        let mut release = metadata().newer("0.1.0").unwrap().unwrap();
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
