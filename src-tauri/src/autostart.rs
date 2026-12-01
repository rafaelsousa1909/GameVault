use crate::db::Database;
use std::{env, ffi::OsString, io, os::windows::ffi::OsStrExt, path::Path, sync::Mutex};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
    RegKey, RegValue,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const ENTRY: &str = "GameVault";
static REGISTRY_CHANGE: Mutex<()> = Mutex::new(());

pub(crate) fn enabled() -> Result<bool, String> {
    let _guard = REGISTRY_CHANGE
        .lock()
        .map_err(|_| "Windows startup settings are unavailable.")?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE) {
        Ok(key) => read_entry(&key)
            .map(|value| value.is_some())
            .map_err(registry_error),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(registry_error(error)),
    }
}

pub(crate) fn set_enabled(database: &Database, enabled: bool) -> Result<(), String> {
    let _guard = REGISTRY_CHANGE
        .lock()
        .map_err(|_| "Windows startup settings are unavailable.")?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let flags = KEY_QUERY_VALUE | KEY_SET_VALUE;
    let key = match hkcu.open_subkey_with_flags(RUN_KEY, flags) {
        Ok(key) => key,
        Err(error) if error.kind() == io::ErrorKind::NotFound && enabled => {
            hkcu.create_subkey_with_flags(RUN_KEY, flags)
                .map_err(registry_error)?
                .0
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return database.save_autostart_enabled(false)
        }
        Err(error) => return Err(registry_error(error)),
    };
    let previous = read_entry(&key).map_err(registry_error)?;
    if enabled {
        let exe =
            env::current_exe().map_err(|error| format!("Could not find GameVault. {error}"))?;
        let command = startup_command(&exe)?;
        key.set_value(ENTRY, &command).map_err(registry_error)?;
    } else if previous.is_some() {
        key.delete_value(ENTRY).map_err(registry_error)?;
    }
    if let Err(error) = database.save_autostart_enabled(enabled) {
        let restored = match &previous {
            Some(value) => key.set_raw_value(ENTRY, value),
            None if enabled => key.delete_value(ENTRY),
            None => Ok(()),
        };
        if let Err(restore_error) = restored {
            return Err(format!(
                "{error} The previous Windows startup entry could not be restored. {restore_error}"
            ));
        }
        return Err(error);
    }
    Ok(())
}

fn startup_command(exe: &Path) -> Result<OsString, String> {
    let mut command = OsString::from("\"");
    command.push(exe);
    command.push("\" --minimized");
    if command.encode_wide().count() > 260 {
        return Err("The GameVault path is too long for a Windows startup entry.".into());
    }
    Ok(command)
}

fn read_entry(key: &RegKey) -> io::Result<Option<RegValue<'_>>> {
    match key.get_raw_value(ENTRY) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn registry_error(error: io::Error) -> String {
    format!("Could not update Windows startup settings. {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_quotes_executable_and_requests_tray_only() {
        let command = startup_command(Path::new(r"C:\My Games\GameVault.exe")).unwrap();
        assert_eq!(command, r#""C:\My Games\GameVault.exe" --minimized"#);
        assert!(startup_command(Path::new(&"a".repeat(260))).is_err());
    }
}
