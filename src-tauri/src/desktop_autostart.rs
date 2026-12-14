use crate::desktop::write_json;
use serde::Serialize;
use std::{env, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, ERROR_UNSUPPORTED_TYPE},
    System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    },
};

const KEY: *const u16 = windows_sys::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: *const u16 = windows_sys::core::w!("NetScope.Desktop");
pub(super) const ARGUMENT: &str = "--netscope-autostart";
const LIMIT: usize = 260;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Status {
    Disabled,
    Registered,
    Moved,
    Conflict,
    Unavailable,
}

#[derive(PartialEq, Eq)]
enum Entry {
    Missing,
    Owned(Vec<u16>),
    Conflict,
}

fn read() -> Result<Entry, &'static str> {
    let mut command = [0u16; LIMIT + 1];
    let mut bytes = size_of_val(&command) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            NAME,
            RRF_RT_REG_SZ,
            null_mut(),
            command.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match result {
        ERROR_FILE_NOT_FOUND => Ok(Entry::Missing),
        ERROR_UNSUPPORTED_TYPE | ERROR_MORE_DATA => Ok(Entry::Conflict),
        ERROR_SUCCESS => {
            let units = (bytes as usize) / size_of::<u16>();
            let command = &command[..units.saturating_sub(1)];
            if !command.contains(&0) && owned(command) {
                Ok(Entry::Owned(command.to_vec()))
            } else {
                Ok(Entry::Conflict)
            }
        }
        _ => Err("Windows startup registration could not be read."),
    }
}

fn owned(command: &[u16]) -> bool {
    let Ok(command) = String::from_utf16(command) else {
        return false;
    };
    let suffix = format!("\" {ARGUMENT}");
    command
        .strip_prefix('"')
        .and_then(|command| command.strip_suffix(&suffix))
        .is_some_and(|path| !path.contains('"') && Path::new(path).is_absolute())
}

fn current_command() -> Result<Vec<u16>, &'static str> {
    let exe = env::current_exe().map_err(|_| "The NetScope EXE path could not be resolved.")?;
    let suffix = format!("\" {ARGUMENT}");
    let command: Vec<u16> = ['"' as u16]
        .into_iter()
        .chain(exe.as_os_str().encode_wide())
        .chain(suffix.encode_utf16())
        .collect();
    if command.len() > LIMIT || !owned(&command) {
        return Err("The NetScope EXE path cannot be used for Windows startup.");
    }
    Ok(command)
}

pub(super) fn status() -> Status {
    match read() {
        Ok(Entry::Missing) => Status::Disabled,
        Ok(Entry::Owned(command)) => match current_command() {
            Ok(current) if current == command => Status::Registered,
            _ => Status::Moved,
        },
        Ok(Entry::Conflict) => Status::Conflict,
        Err(_) => Status::Unavailable,
    }
}

pub(super) fn set(enabled: bool, directory: &Path) -> Result<(), &'static str> {
    let entry = read()?;
    let previous = match &entry {
        Entry::Missing => None,
        Entry::Owned(value) => Some(value),
        Entry::Conflict => return Err("The startup entry is occupied by a different command."),
    };
    let requested = enabled.then(current_command).transpose()?;
    if requested.as_ref() == previous {
        return Ok(());
    }
    let backup = directory.join("backups").join("autostart-before.json");
    write_json(
        &backup,
        &previous.map(|value| String::from_utf16_lossy(value)),
    )
    .map_err(|_| "The previous startup registration could not be backed up.")?;
    if read()? != entry {
        return Err("The Windows startup entry changed. Reopen Desktop settings and try again.");
    }

    let result = unsafe {
        if let Some(mut command) = requested {
            command.push(0);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                NAME,
                REG_SZ,
                command.as_ptr().cast(),
                size_of_val(command.as_slice()) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME)
        }
    };
    if result == ERROR_SUCCESS || (!enabled && result == ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err("Windows startup registration could not be changed.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_requires_a_quoted_absolute_path_and_the_exact_marker() {
        let command = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        assert!(owned(&command(
            r#""C:\Moved NetScope\renamed.exe" --netscope-autostart"#
        )));
        assert!(!owned(&command(
            r#""C:\Other\app.exe" --netscope-autostart --extra"#
        )));
        assert!(!owned(&command(r#""netscope.exe" --netscope-autostart"#)));
        assert!(!owned(&command(r#""C:\Other\app.exe""#)));
    }
}
