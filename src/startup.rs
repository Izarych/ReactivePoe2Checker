use std::{ffi::OsString, io, path::Path};
use winreg::{RegKey, enums::*};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "ReactivePoe2Checker";

pub fn apply(enabled: bool) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .create_subkey_with_flags(KEY, KEY_QUERY_VALUE | KEY_SET_VALUE)?
        .0;
    configure(&key, &exe, enabled)
}

fn configure(key: &RegKey, exe: &Path, enabled: bool) -> io::Result<()> {
    let existing = match key.get_value::<OsString, _>(NAME) {
        Ok(value) => Some(value),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if enabled {
        let mut command = OsString::from("\"");
        command.push(exe);
        command.push("\"");
        if existing.as_ref() != Some(&command) {
            key.set_value(NAME, &command)?;
        }
    } else if existing.is_some() {
        key.delete_value(NAME)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_command_tracks_moves_and_can_be_disabled() {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let name = format!(r"Software\ReactivePoe2CheckerTest-{}", std::process::id());
        let (key, _) = root.create_subkey(&name).unwrap();
        let first = Path::new(r"D:\Путь с пробелами\ReactivePoe2Checker.exe");
        let moved = Path::new(r"D:\New\ReactivePoe2Checker.exe");
        configure(&key, first, true).unwrap();
        assert_eq!(
            key.get_value::<String, _>(NAME).unwrap(),
            format!("\"{}\"", first.display())
        );
        configure(&key, moved, true).unwrap();
        assert_eq!(
            key.get_value::<String, _>(NAME).unwrap(),
            format!("\"{}\"", moved.display())
        );
        configure(&key, moved, false).unwrap();
        configure(&key, moved, false).unwrap();
        assert_eq!(
            key.get_raw_value(NAME).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        drop(key);
        root.delete_subkey(&name).unwrap();
    }
}
