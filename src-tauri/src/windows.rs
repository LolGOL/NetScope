use ::windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion, Win32::System::SystemInformation::OSVERSIONINFOW,
};

pub(crate) fn version() -> Option<String> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // The buffer has the size and layout required by RtlGetVersion.
    let status = unsafe { RtlGetVersion(&mut info) };

    (status == 0).then(|| {
        format!(
            "Windows NT {}.{} (build {})",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        )
    })
}
