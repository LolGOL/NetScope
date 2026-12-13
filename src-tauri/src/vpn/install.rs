use std::path::{Path, PathBuf};

pub(super) struct Install {
    pub(super) directory: PathBuf,
    pub(super) executable: Option<PathBuf>,
    pub(super) version: Option<String>,
}

pub(super) fn discover() -> Option<Install> {
    let redirected = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let known = platform::local_data();
    discover_in([redirected, known])
}

pub(super) fn discover_in(roots: impl IntoIterator<Item = Option<PathBuf>>) -> Option<Install> {
    roots
        .into_iter()
        .flatten()
        .map(|root| root.join("StealthSurf VPN"))
        .filter(|directory| directory.is_absolute())
        .find_map(|directory| {
            let cli = directory.join("stealthsurf.exe");
            let desktop = directory.join("stealthsurf-desktop.exe");
            let executable = cli.is_file().then_some(cli);
            if executable.is_none() && !desktop.is_file() {
                return None;
            }
            let version = platform::file_version(&desktop)
                .or_else(|| executable.as_deref().and_then(platform::file_version));
            Some(Install {
                directory,
                executable,
                version,
            })
        })
}

pub(super) fn logs() -> Option<PathBuf> {
    [
        std::env::var_os("APPDATA").map(PathBuf::from),
        platform::roaming_data(),
    ]
    .into_iter()
    .flatten()
    .filter(|root| root.is_absolute())
    .map(|root| root.join("StealthSurfDesktop").join("logs"))
    .find(|path| path.is_dir())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
        ptr,
    };
    use windows_sys::{
        Win32::{Storage::FileSystem as fs, System::Com::CoTaskMemFree, UI::Shell},
        core::GUID,
    };

    pub(super) fn local_data() -> Option<PathBuf> {
        known_folder(&Shell::FOLDERID_LocalAppData)
    }

    pub(super) fn roaming_data() -> Option<PathBuf> {
        known_folder(&Shell::FOLDERID_RoamingAppData)
    }

    fn known_folder(id: &GUID) -> Option<PathBuf> {
        let mut raw = ptr::null_mut();
        // On success Shell allocates a terminated UTF-16 string owned by the caller.
        let result = unsafe { Shell::SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut raw) };
        let path = if result >= 0 && !raw.is_null() {
            let mut length = 0;
            unsafe {
                while *raw.add(length) != 0 {
                    length += 1;
                }
                Some(PathBuf::from(OsString::from_wide(
                    std::slice::from_raw_parts(raw, length),
                )))
            }
        } else {
            None
        };
        unsafe { CoTaskMemFree(raw.cast()) };
        path
    }

    pub(super) fn file_version(path: &Path) -> Option<String> {
        let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut handle = 0;
        let len = unsafe { fs::GetFileVersionInfoSizeW(path.as_ptr(), &mut handle) };
        if len == 0 || len > 1024 * 1024 {
            return None;
        }
        let mut buffer = vec![0_u8; len as usize];
        let mut value = ptr::null_mut();
        let mut size = 0;
        let root = [b'\\' as u16, 0];
        unsafe {
            if fs::GetFileVersionInfoW(path.as_ptr(), 0, len, buffer.as_mut_ptr().cast()) == 0
                || fs::VerQueryValueW(buffer.as_ptr().cast(), root.as_ptr(), &mut value, &mut size)
                    == 0
                || value.is_null()
                || (size as usize) < std::mem::size_of::<fs::VS_FIXEDFILEINFO>()
            {
                return None;
            }
            let version = value.cast::<fs::VS_FIXEDFILEINFO>().read_unaligned();
            let (ms, ls) = (version.dwFileVersionMS, version.dwFileVersionLS);
            if version.dwSignature != 0xfeef04bd || (ms == 0 && ls == 0) {
                return None;
            }
            let mut version = format!("{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16);
            if ls & 0xffff != 0 {
                version.push_str(&format!(".{}", ls & 0xffff));
            }
            Some(version)
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) fn local_data() -> Option<PathBuf> {
        None
    }
    pub(super) fn roaming_data() -> Option<PathBuf> {
        None
    }
    pub(super) fn file_version(_: &Path) -> Option<String> {
        None
    }
}
