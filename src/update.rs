use crate::platform::{Action, Window};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::TempDir;

const REPO: &str = "Izarych/ReactivePoe2Checker";
const EXE: &str = "ReactivePoe2Checker.exe";
const MAX_ZIP: u64 = 96 << 20;
const MAX_UNPACKED: u64 = 192 << 20;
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
        let name = format!("ReactivePoe2Checker-v{version}-win-x64.zip");
        let asset = self
            .assets
            .into_iter()
            .find(|a| a.name == name && (1..=MAX_ZIP).contains(&a.size))
            .ok_or("Архив для Windows ещё не опубликован")?;
        let hex = asset
            .digest
            .as_deref()
            .and_then(|s| s.strip_prefix("sha256:"))
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("GitHub не предоставил SHA-256 архива")?;
        let digest =
            std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap());
        Ok(Some(Release {
            url: format!("https://github.com/{REPO}/releases/download/v{version}/{name}"),
            version,
            digest,
            size: asset.size,
            notes: self.body.unwrap_or_default(),
        }))
    }
}

fn latest() -> Result<Option<Release>, String> {
    let response = crate::scout::client()
        .and_then(|c| {
            c.get(format!(
                "https://api.github.com/repos/{REPO}/releases/latest"
            ))
            .send()
        })
        .map_err(|_| "Нет связи с GitHub")?;
    if response.status().as_u16() == 404 {
        return Ok(None);
    }
    response
        .error_for_status()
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
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("ReactivePoe2Checker/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "Не удалось запустить загрузку")?;
    let response = client
        .get(&release.url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| "Не удалось скачать обновление")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    stage(response, &release, exe.parent().unwrap()).map_err(|e| e.to_string())
}

pub struct Prepared {
    dir: TempDir,
    files: Vec<PathBuf>,
}

// Accept the portable package layout only. In particular a release cannot
// overwrite settings, create arbitrary files or supply a launch command.
fn permitted(name: &str) -> bool {
    matches!(name, EXE | "NOTICE.txt" | "market/index.json")
        || name
            .strip_prefix("market/")
            .and_then(|n| n.strip_suffix(".gz"))
            .is_some_and(|s| {
                !s.is_empty()
                    && s.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                    })
            })
}

fn stage(source: impl Read, release: &Release, folder: &Path) -> io::Result<Prepared> {
    let dir = tempfile::Builder::new()
        .prefix(".reactive-")
        .tempdir_in(folder)?;
    let mut archive = tempfile::tempfile_in(dir.path())?;
    let mut hash = Sha256::new();
    let mut source = source.take(release.size + 1);
    let mut buffer = [0u8; 32768];
    let mut size = 0;
    loop {
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        io::Write::write_all(&mut archive, &buffer[..n])?;
        size += n as u64;
    }
    if size != release.size || hash.finalize().as_slice() != release.digest {
        return Err(io::Error::other("Архив не прошёл проверку SHA-256"));
    }
    let mut zip = zip::ZipArchive::new(archive)?;
    if zip.len() > 512 {
        return Err(io::Error::other("Слишком много файлов"));
    }
    fs::create_dir(dir.path().join("market"))?;
    let mut files = vec![];
    let mut remaining = MAX_UNPACKED;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        let name = entry.name()?.into_owned();
        let length = entry.size();
        if !entry.is_file() || !permitted(&name) || length == 0 || length > remaining {
            return Err(io::Error::other("Некорректное содержимое архива"));
        }
        let path = PathBuf::from(&name);
        let mut output = fs::File::create_new(dir.path().join(&path))?;
        if io::copy(&mut entry.take(length + 1), &mut output)? != length {
            return Err(io::Error::other("Повреждённый архив"));
        }
        remaining -= length;
        if name != EXE {
            files.push(path);
        }
    }
    for file in [EXE, "NOTICE.txt", "market/index.json"] {
        if !dir.path().join(file).is_file() {
            return Err(io::Error::other("Неполный архив"));
        }
    }
    files.push(EXE.into());
    Ok(Prepared { dir, files })
}

fn previous(exe: &Path, pid: u32) -> PathBuf {
    exe.with_file_name(format!(".reactive-previous-{pid}.exe"))
}

impl Prepared {
    pub fn install(self) -> io::Result<()> {
        let exe = std::env::current_exe()?;
        self.replace(&exe, || {
            Command::new(&exe)
                .arg("--updated")
                .arg(std::process::id().to_string())
                .spawn()?;
            Ok(())
        })
    }

    fn replace(self, exe: &Path, restart: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let folder = exe.parent().unwrap();
        let market = folder.join("market");
        if market.try_exists()? {
            if !market.symlink_metadata()?.is_dir()
                || market.canonicalize()?.parent() != Some(&folder.canonicalize()?)
            {
                return Err(io::Error::other("Проверьте папку market"));
            }
        } else {
            fs::create_dir(&market)?;
        }
        let mut backups: Vec<(PathBuf, Option<PathBuf>)> = vec![];
        let result = (|| {
            for file in self.files {
                let (target, backup) = if file == Path::new(EXE) {
                    // A running Windows executable may be renamed, but cannot
                    // be deleted until its process exits. Install it last.
                    (exe.to_owned(), previous(exe, std::process::id()))
                } else {
                    (
                        folder.join(&file),
                        self.dir.path().join(format!("backup-{}", backups.len())),
                    )
                };
                let saved = if target.try_exists()? {
                    if !target.symlink_metadata()?.is_file() || backup.try_exists()? {
                        return Err(io::Error::other("Файл обновления занят"));
                    }
                    fs::rename(&target, &backup)?;
                    Some(backup)
                } else {
                    None
                };
                backups.push((target.clone(), saved));
                fs::rename(self.dir.path().join(file), target)?;
            }
            restart()
        })();
        if result.is_err() {
            let mut failed = false;
            for (file, backup) in backups.into_iter().rev() {
                if let Some(old) = backup {
                    failed |= fs::rename(old, file).is_err();
                } else {
                    let _ = fs::remove_file(file);
                }
            }
            if failed {
                return Err(io::Error::other(format!(
                    "Проверьте резервные копии: {}",
                    self.dir.keep().display()
                )));
            }
        }
        result
    }
}

pub fn after_restart(pid: u32) {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            WaitForSingleObject(handle, 15000);
            CloseHandle(handle);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(previous(&exe, pid));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn metadata() -> Metadata {
        Metadata {
            tag_name: "v0.10.0".into(),
            draft: false,
            prerelease: false,
            body: Some("new".into()),
            assets: vec![Asset {
                name: "ReactivePoe2Checker-v0.10.0-win-x64.zip".into(),
                digest: Some(format!("sha256:{}", "ab".repeat(32))),
                size: 12,
            }],
        }
    }

    #[test]
    fn only_new_stable_windows_releases_with_a_digest() {
        let release = metadata().newer("0.9.9").unwrap().unwrap();
        assert_eq!(release.digest, [0xab; 32]);
        assert_eq!(release.notes, "new");
        assert!(
            release
                .url
                .ends_with("/v0.10.0/ReactivePoe2Checker-v0.10.0-win-x64.zip")
        );
        assert!(metadata().newer("0.10.0").unwrap().is_none());
        assert!(metadata().newer("1.0.0").unwrap().is_none());
        let mut meta = metadata();
        meta.prerelease = true;
        assert!(meta.newer("0.1.0").unwrap().is_none());
        let mut meta = metadata();
        meta.assets[0].digest = None;
        assert!(meta.newer("0.1.0").is_err());
    }

    fn package(extra: &str) -> (Vec<u8>, Release) {
        let mut writer = zip::ZipWriter::new(Cursor::new(vec![]));
        for name in [EXE, "NOTICE.txt", "market/index.json", extra] {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"new").unwrap();
        }
        let data = writer.finish().unwrap().into_inner();
        let mut release = metadata().newer("0.1.0").unwrap().unwrap();
        release.digest = Sha256::digest(&data).into();
        release.size = data.len() as u64;
        (data, release)
    }

    #[test]
    fn rejects_tampering_and_unexpected_files() {
        let folder = tempfile::tempdir().unwrap();
        let (mut data, release) = package("market/ring.gz");
        data[8] ^= 1;
        assert!(stage(&data[..], &release, folder.path()).is_err());
        let (data, release) = package("settings.json");
        assert!(stage(&data[..], &release, folder.path()).is_err());
        for name in [
            "../other.exe",
            "market/../../x.gz",
            "market/x:foo.gz",
            "x.dll",
            "market\\x.gz",
        ] {
            assert!(!permitted(name));
        }
    }

    #[test]
    fn upgrades_and_rolls_back_without_overwriting_settings() {
        let (data, release) = package("market/ring.gz");
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let exe = dir.join("My App.exe");
        let index = dir.join("market/index.json");
        let settings = dir.join("settings.json");
        fs::create_dir(dir.join("market")).unwrap();
        for f in [&exe, &index, &settings] {
            fs::write(f, "old").unwrap();
        }
        let prepared = stage(&data[..], &release, dir).unwrap();
        assert!(
            prepared
                .replace(&exe, || Err(io::Error::other("failed to start")))
                .is_err()
        );
        for f in [&exe, &index, &settings] {
            assert_eq!(fs::read(f).unwrap(), b"old");
        }
        assert!(!dir.join("market/ring.gz").exists());
        stage(&data[..], &release, dir)
            .unwrap()
            .replace(&exe, || Ok(()))
            .unwrap();
        assert_eq!(fs::read(exe).unwrap(), b"new");
        assert_eq!(fs::read(index).unwrap(), b"new");
        assert_eq!(fs::read(settings).unwrap(), b"old");
    }
}
