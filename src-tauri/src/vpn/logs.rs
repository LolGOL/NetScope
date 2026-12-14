use super::{DiagnosticKind, DiagnosticSource};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const LIMIT: usize = 16 * 1024;
const MAX_LINE: usize = 4096;

pub(super) struct Logs {
    readers: [Tail; 3],
}

impl Logs {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            readers: [
                Tail::new(root.join("xray.log"), DiagnosticSource::Xray),
                Tail::new(root.join("ferrum.log"), DiagnosticSource::Ferrum),
                Tail::new(root.join("sing-box-tun.log"), DiagnosticSource::SingBoxTun),
            ],
        }
    }

    pub(super) fn poll(&mut self) -> (usize, Vec<(DiagnosticSource, DiagnosticKind)>) {
        let mut available = 0;
        let mut events = Vec::new();
        for tail in &mut self.readers {
            if tail.poll(&mut events).is_ok() {
                available += 1;
            }
        }
        (available, events)
    }

    pub(super) fn skip_existing(&mut self) {
        for tail in &mut self.readers {
            let _ = tail.skip_existing();
        }
    }
}

struct Tail {
    path: PathBuf,
    source: DiagnosticSource,
    identity: Option<u64>,
    offset: u64,
    partial: Vec<u8>,
    discard_line: bool,
}

impl Tail {
    fn new(path: PathBuf, source: DiagnosticSource) -> Self {
        Self {
            path,
            source,
            identity: None,
            offset: 0,
            partial: Vec::new(),
            discard_line: false,
        }
    }

    fn skip_existing(&mut self) -> io::Result<()> {
        let mut file = File::open(&self.path)?;
        let size = file.metadata()?.len();
        self.identity = Some(file_identity(&file)?);
        self.offset = size;
        self.partial.clear();
        self.discard_line = false;
        if size > 0 {
            file.seek(SeekFrom::Start(size - 1))?;
            let mut last = [0];
            file.read_exact(&mut last)?;
            self.discard_line = last[0] != b'\n';
        }
        Ok(())
    }

    fn poll(&mut self, events: &mut Vec<(DiagnosticSource, DiagnosticKind)>) -> io::Result<()> {
        let mut file = File::open(&self.path)?;
        let size = file.metadata()?.len();
        let identity = file_identity(&file)?;
        if self.identity != Some(identity) || self.offset > size {
            self.identity = Some(identity);
            self.offset = 0;
            self.partial.clear();
            self.discard_line = false;
        }
        if size.saturating_sub(self.offset) > LIMIT as u64 {
            self.offset = size - LIMIT as u64;
            self.partial.clear();
            self.discard_line = true;
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut data = Vec::new();
        file.take(LIMIT as u64).read_to_end(&mut data)?;
        self.offset += data.len() as u64;
        for byte in data {
            if byte == b'\n' {
                if !self.discard_line
                    && let Some(kind) = classify(&self.partial)
                {
                    events.push((self.source, kind));
                }
                self.discard_line = false;
                self.partial.clear();
            } else if !self.discard_line {
                if self.partial.len() == MAX_LINE {
                    self.discard_line = true;
                    self.partial.clear();
                } else {
                    self.partial.push(byte);
                }
            }
        }
        Ok(())
    }
}

pub(super) fn classify(line: &[u8]) -> Option<DiagnosticKind> {
    use DiagnosticKind::*;
    let line = String::from_utf8_lossy(line).to_ascii_lowercase();
    let has = |values: &[&str]| values.iter().any(|value| line.contains(value));
    let timeout = has(&["timeout", "timed out", "deadline exceeded"]);
    let dns = has(&["dns", "lookup"]);
    Some(if dns && timeout {
        DnsTimeout
    } else if dns && has(&["empty response", "no answer", "empty answer"]) {
        DnsEmptyResponse
    } else if has(&["connection reset", "forcibly closed", "econnreset"]) {
        ConnectionReset
    } else if line
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == "eof")
    {
        Eof
    } else if has(&["reconnect", "re-connect"]) {
        Reconnect
    } else if has(&["transport error", "broken pipe", "handshake failed"]) {
        TransportError
    } else if has(&[
        "[error]",
        "[warning]",
        " error ",
        " warn ",
        "level=error",
        "level=warn",
    ]) {
        Unknown
    } else {
        return None;
    })
}

#[cfg(windows)]
fn file_identity(file: &File) -> io::Result<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The File remains open while Win32 writes the identity.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow))
}

#[cfg(unix)]
fn file_identity(file: &File) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.ino())
}
