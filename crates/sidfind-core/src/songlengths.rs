//! Builds the old-format `DOCUMENTS/Songlengths.txt` from `DOCUMENTS/Songlengths.md5`, the new format that
//! HVSC publishes. Players that only know the old format read this file.
//!
//! This is a port of HVSC's `ConvertMd5ToSldbTxt.py`, the converter that the HVSC FAQ (section "THE OLD FORMAT")
//! names as the tool for this. The script states no licence. The output matches the script's byte for byte on
//! release 85. The MD5 of each SID file is computed the way the old format defines it, over the SID data and
//! the header fields that the old format keeps (see `old_hash`).

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};

use crate::api::Control;

const LOAD_ADDRESS_SIZE: usize = 2;
const MAX_SID_DATA_SIZE: usize = 0x10000 + LOAD_ADDRESS_SIZE;
const MAX_SID_HEADER_SIZE: usize = 0x7c;
/// The CIA speed byte the old format hashes for a song that runs at 60 Hz (VBI), 0 otherwise.
const CIA_SPEED: u8 = 60;
/// The NTSC clock byte the old format hashes for an NTSC tune.
const NTSC_CLOCK: u8 = 2;

/// The old format's lengths for one new-format line: `3:57.250 1:02` becomes `3:57 1:02`.
/// Milliseconds round to the nearest second (up from 5 tenths), and a zero length becomes one second.
fn lengths(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut times = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match time_at(bytes, i) {
            Some((end, minutes, seconds, tenth)) => {
                let (mut minutes, mut seconds) = (minutes, seconds);
                if tenth.is_some_and(|t| t >= 5) {
                    seconds += 1;
                    if seconds == 60 {
                        seconds = 0;
                        minutes += 1;
                    }
                }
                if minutes == 0 && seconds == 0 {
                    seconds = 1;
                }
                times.push(format!("{minutes}:{seconds:02}"));
                i = end;
            }
            None => i += 1,
        }
    }
    times.join(" ")
}

/// Matches `([0-9]{1,2}):([0-9]{2})(\.[0-9]*)?` at `at`, the same pattern the script searches with. Returns
/// the end of the match, the minutes, the seconds and the first digit after the dot (the tenths), if any.
fn time_at(bytes: &[u8], at: usize) -> Option<(usize, u32, u32, Option<u8>)> {
    let digits = |from: usize, len: usize| {
        bytes
            .get(from..from + len)
            .filter(|s| s.iter().all(u8::is_ascii_digit))
    };
    let value = |s: &[u8]| s.iter().fold(0u32, |n, d| n * 10 + u32::from(d - b'0'));
    let minutes_len = [2, 1]
        .into_iter()
        .find(|&len| digits(at, len).is_some() && bytes.get(at + len) == Some(&b':'))?;
    let minutes = value(digits(at, minutes_len)?);
    let colon = at + minutes_len;
    let seconds = value(digits(colon + 1, 2)?);
    let mut end = colon + 3;
    let mut tenth = None;
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        tenth = bytes
            .get(end)
            .filter(|c| c.is_ascii_digit())
            .map(|c| c - b'0');
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    Some((end, minutes, seconds, tenth))
}

/// Decodes bytes as Latin-1 (one character per byte), the encoding of the song length database.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Finds `path` (HVSC-style, `/` or `\\` separated) below `base`, matching each component ignoring ASCII case, and
/// returns the real path. `None` when a component is missing or the path tries to leave `base`.
fn locate(base: &Path, path: &str) -> Option<PathBuf> {
    let mut current = base.to_path_buf();
    for part in path.split(['/', '\\']).filter(|s| !s.is_empty()) {
        if part == "." || part == ".." {
            return None;
        }
        current.push(find_child(&current, part)?);
    }
    Some(current)
}

/// The name of the child of `dir` that matches `name` ignoring ASCII case, if any.
fn find_child(dir: &Path, name: &str) -> Option<OsString> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.file_name())
        .find(|file_name| file_name.to_string_lossy().eq_ignore_ascii_case(name))
}

/// The old-format MD5 of the SID file at `path`, as 32 hex digits. `None` when the file is missing or too
/// short to be a SID file. The script writes 32 zeros for such files and so does the caller.
fn old_hash(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    fs::File::open(path)
        .ok()?
        .take((MAX_SID_DATA_SIZE + MAX_SID_HEADER_SIZE) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    let at = |i: usize| buf.get(i).copied();
    // slices clamp to the buffer, as the script's do
    let span = |from: usize, to: usize| &buf[from.min(buf.len())..to.min(buf.len())];

    let rsid = buf.get(0..4) == Some(b"RSID");
    let mut data_offset = usize::from(at(0x07)?) + (usize::from(at(0x06)?) << 8);
    let load_address = usize::from(at(0x09)?) + (usize::from(at(0x08)?) << 8);
    if load_address == 0 {
        data_offset += LOAD_ADDRESS_SIZE;
    }
    let songs = usize::from(at(0x0f)?) + (usize::from(at(0x0e)?) << 8);
    let speed_flags = if rsid {
        u32::MAX
    } else {
        u32::from_be_bytes([at(0x12)?, at(0x13)?, at(0x14)?, at(0x15)?])
    };
    let flags = if data_offset >= 0x77 {
        Some(at(0x77)?)
    } else {
        None
    };
    let ntsc = flags.is_some_and(|f| f & 0x0c == 0x08);
    let play_sid_specific = !rsid && flags.is_some_and(|f| f & 0x02 != 0);

    let mut hash = Md5::new();
    hash.update(span(data_offset, buf.len()));
    for i in [0x0b, 0x0a, 0x0d, 0x0c, 0x0f, 0x0e] {
        hash.update(span(i, i + 1));
    }
    for i in 0..songs {
        let speed = if play_sid_specific {
            speed_flags & (1 << (i % 32)) != 0
        } else {
            speed_flags & (1 << i.min(31)) != 0
        };
        hash.update([if speed { CIA_SPEED } else { 0 }]);
    }
    if ntsc {
        hash.update([NTSC_CLOCK]);
    }
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The outcome of a conversion.
#[derive(Clone, Debug, PartialEq)]
pub struct Converted {
    /// The full text of `Songlengths.txt`.
    pub text: String,
    /// Number of SID files that were missing or unreadable. Their hashes are written as zeros.
    pub missing: usize,
}

/// Converts the Songlengths.md5 text of the collection at `root`. Each SID file is looked up under `root`,
/// by the path in the `; /...` comment that precedes its line.
pub fn convert(root: &Path, md5_text: &str) -> Result<Converted, String> {
    let text = md5_text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = text.lines();
    let database = lines.next().ok_or("Songlengths.md5 is empty")?;
    let mut out = format!("{database}\n");
    let mut missing = 0;
    let mut file: Option<&str> = None;
    for line in lines {
        if let Some(path) = line.strip_prefix("; /") {
            file = Some(path);
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let path = file.ok_or("a song length line comes before any file comment")?;
        let times = lengths(line.get(33..).unwrap_or(""));
        let hash = match old_hash(&root.join(path)) {
            Some(hash) => hash,
            None => match locate(root, path).and_then(|p| old_hash(&p)) {
                Some(hash) => hash,
                None => {
                    missing += 1;
                    "0".repeat(32)
                }
            },
        };
        out.push_str(&format!("{hash}={times}\n"));
    }
    Ok(Converted { text: out, missing })
}

/// MD5 of the whole file at `path` as 32 hex digits, `None` when it can't be read.
fn file_md5(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hash = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buf).ok()? {
            0 => break,
            n => hash.update(&buf[..n]),
        }
    }
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Checks every SID file listed in `DOCUMENTS/Songlengths.md5` (an MD5 of the whole file per `; /path` entry)
/// against the collection at `root`. A release carries its own manifest, so this catches a truncated or corrupt
/// download. It cannot detect a mirror that serves a consistent but forged collection, because the manifest comes
/// from the same source.
///
/// Returns the number of files checked. Fails on the first problems: a missing manifest, a missing file or a
/// different hash.
pub fn verify(root: &Path, ctl: &Control) -> Result<usize, String> {
    let source = root.join("DOCUMENTS").join("Songlengths.md5");
    let bytes = fs::read(&source).map_err(|e| {
        format!(
            "cannot read {} to verify the download: {e}",
            source.display()
        )
    })?;
    let text = latin1(&bytes).replace("\r\n", "\n").replace('\r', "\n");
    let (mut checked, mut problems) = (0, Vec::new());
    let mut file: Option<&str> = None;
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("; /") {
            file = Some(path);
            continue;
        }
        let (Some(path), Some((hash, _))) = (file, line.split_once('=')) else {
            continue;
        };
        if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if ctl.cancelled() {
            return Err(crate::api::CANCELLED.into());
        }
        let target = if root.join(path).is_file() {
            Some(root.join(path))
        } else {
            locate(root, path)
        };
        match target.as_deref().and_then(file_md5) {
            Some(actual) if actual.eq_ignore_ascii_case(hash) => checked += 1,
            Some(_) => problems.push(format!("{path}: content differs")),
            None => problems.push(format!("{path}: missing or unreadable")),
        }
    }
    if !problems.is_empty() {
        let more = problems.len().saturating_sub(5);
        problems.truncate(5);
        let tail = if more > 0 {
            format!(" (and {more} more)")
        } else {
            String::new()
        };
        return Err(format!(
            "verification failed, {}{tail}",
            problems.join("; ")
        ));
    }
    if checked == 0 {
        return Err("Songlengths.md5 lists no files to verify against".into());
    }
    Ok(checked)
}

/// Writes `DOCUMENTS/Songlengths.txt` of the collection at `root` from its `DOCUMENTS/Songlengths.md5`.
/// Returns `Ok(None)` without writing when the collection has no Songlengths.md5. Otherwise returns the number
/// of SID files that were missing (their hashes are written as zeros), and reports it through `ctl`.
pub fn write(root: &Path, ctl: &Control) -> Result<Option<usize>, String> {
    let documents = root.join("DOCUMENTS");
    let source = documents.join("Songlengths.md5");
    if !source.is_file() {
        return Ok(None);
    }
    let md5_text = fs::read_to_string(&source)
        .map_err(|e| format!("cannot read {}: {e}", source.display()))?;
    let converted = convert(root, &md5_text)?;
    if converted.missing > 0 {
        ctl.say(|| {
            format!(
                "Songlengths.txt: {} SID file(s) not found, their lengths will not match",
                converted.missing
            )
        });
    }
    let dest = documents.join("Songlengths.txt");
    fs::write(&dest, &converted.text)
        .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    Ok(Some(converted.missing))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_detects_corrupt_and_missing_files() {
        let root = std::env::temp_dir().join(format!("sidfind-verify-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("DOCUMENTS")).unwrap();
        fs::create_dir_all(root.join("A")).unwrap();
        fs::write(root.join("A/t.sid"), b"hello").unwrap();
        // md5("hello")
        let manifest = "[Database]\n; /A/t.sid\n5d41402abc4b2a76b9719d911017c592=1:00\n";
        fs::write(root.join("DOCUMENTS/Songlengths.md5"), manifest).unwrap();
        let ctl = Control::default();
        assert_eq!(verify(&root, &ctl), Ok(1));
        fs::write(root.join("A/t.sid"), b"hellO").unwrap();
        assert!(verify(&root, &ctl).unwrap_err().contains("content differs"));
        fs::remove_file(root.join("A/t.sid")).unwrap();
        assert!(verify(&root, &ctl).unwrap_err().contains("missing"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rounds_tenths_and_drops_milliseconds() {
        assert_eq!(lengths("3:57 1:02"), "3:57 1:02");
        assert_eq!(lengths("3:57.250 1:02.5 0:06.499"), "3:57 1:03 0:06");
        assert_eq!(lengths("0:00 0:00.4"), "0:01 0:01");
        assert_eq!(lengths("0:59.5"), "1:00");
        assert_eq!(lengths("1:59.9"), "2:00");
        assert_eq!(lengths("1:02."), "1:02");
    }

    #[test]
    fn matches_the_pattern_inside_longer_text() {
        assert_eq!(lengths("123:45"), "23:45");
        assert_eq!(lengths("1:234"), "1:23");
        assert_eq!(lengths("12:3 1:02"), "1:02");
        assert_eq!(lengths(""), "");
    }

    #[test]
    fn writes_the_header_comments_and_hashes_of_missing_files() {
        let root = std::env::temp_dir().join(format!("sidfind-songlengths-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("DOCUMENTS")).unwrap();
        let md5 = "[Database]\r\n; /MUSICIANS/X/Nobody.sid\r\n0123456789abcdef0123456789abcdef=3:57.5 1:02\r\n";
        let converted = convert(&root, md5).unwrap();
        assert_eq!(
            converted.text,
            "[Database]\n; /MUSICIANS/X/Nobody.sid\n00000000000000000000000000000000=3:58 1:02\n"
        );
        assert_eq!(converted.missing, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hashes_the_sid_header_fields_the_old_format_keeps() {
        // a minimal PSID with one song, load address 0 (so the two-byte address is in the data),
        // ntsc flag set and the play-sid-specific speed bit clear
        let root =
            std::env::temp_dir().join(format!("sidfind-songlengths-hash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut sid = vec![0u8; 0x7c + 4];
        sid[0..4].copy_from_slice(b"PSID");
        sid[5] = 0x02; // version 2 header length
        sid[6] = 0x00;
        sid[7] = 0x7c; // data offset
        sid[0x0e] = 0x00;
        sid[0x0f] = 0x01; // one song
        sid[0x77] = 0x08; // ntsc
        sid[0x7c..].copy_from_slice(&[0x00, 0x10, 0xea, 0x60]);
        let path = root.join("t.sid");
        fs::write(&path, &sid).unwrap();
        let hash = old_hash(&path).unwrap();
        assert_eq!(hash.len(), 32);
        assert_ne!(hash, "0".repeat(32));
        // the hash does not depend on the file name, only on the content
        let copy = root.join("u.sid");
        fs::write(&copy, &sid).unwrap();
        assert_eq!(old_hash(&copy).unwrap(), hash);
        let _ = fs::remove_dir_all(&root);
    }
}
