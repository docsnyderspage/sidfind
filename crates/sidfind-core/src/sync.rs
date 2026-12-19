//! Brings a local HVSC collection up to the latest published release.
//!
//! HVSC publishes the whole collection as `HVSC_<n>-all-of-them.7z`. A sync downloads the newest one and unpacks it
//! next to the collection, checks it against its own manifest (see [`crate::songlengths::verify`]) and then swaps
//! the two. A failed or cancelled sync leaves the old collection alone. HVSC no longer ships the old-format
//! `DOCUMENTS/Songlengths.txt`, so it is rebuilt from `Songlengths.md5` (see [`crate::songlengths`]).
//!
//! The small `HVSC_Update_<n>.7z` scripts are deliberately not used: applying them took longer than the full
//! download on a fast connection, needed a copy of the collection and an implementation of the update format.

use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::api::{CANCELLED, Control};
use crate::songlengths;

/// Where the archives are published. The page https://hvsc.c64.org/downloads has no
/// machine-readable links, so this mirror's directory listing is used.
pub const DEFAULT_MIRROR: &str = "https://hvsc.brona.dk/HVSC/";

/// What a sync found or did.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncSummary {
    /// The release that is now (or, for a check, was found to be) the newest.
    pub latest: u32,
    /// The release that was in the folder before, if it could be told.
    pub previous: Option<u32>,
    /// False when the folder already had the latest release and nothing was downloaded.
    pub updated: bool,
    /// Number of files unpacked.
    pub files: usize,
}

/// The release number of the collection at `root`, from `DOCUMENTS/hv_sids.txt`
/// (a line `Release 85`). `None` when it is not an HVSC or the number can't be read.
pub fn local_version(root: &Path) -> Option<u32> {
    parse_release(&fs::read_to_string(root.join("DOCUMENTS/hv_sids.txt")).ok()?)
}

fn parse_release(text: &str) -> Option<u32> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("Release ")?.trim().parse().ok())
}

/// The newest release named in a directory listing, from its `HVSC_<n>-all-of-them.7z` links.
fn parse_latest(listing: &str) -> Option<u32> {
    listing
        .split("HVSC_")
        .skip(1)
        .filter_map(|rest| {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            rest[digits..]
                .starts_with("-all-of-them.7z")
                .then(|| rest[..digits].parse().ok())?
        })
        .max()
}

/// True when the folder needs the latest release: it is not an HVSC, or older. A folder that is newer than
/// the mirror (which may lag behind) is never replaced by an older release.
fn behind(previous: Option<u32>, latest: u32) -> bool {
    !previous.is_some_and(|p| p >= latest)
}

fn archive_name(version: u32) -> String {
    format!("HVSC_{version}-all-of-them.7z")
}

fn agent() -> ureq::Agent {
    // ureq is built without a TLS crypto provider (see Cargo.toml); install ring once. An error
    // only means that the application has already installed one.
    static PROVIDER: std::sync::Once = std::sync::Once::new();
    PROVIDER.call_once(|| {
        #[allow(deprecated)]
        // the ring provider lacks post-quantum key exchange, which this download does not need
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .build()
        .into()
}

fn base(mirror: &str) -> String {
    if mirror.ends_with('/') {
        mirror.to_string()
    } else {
        format!("{mirror}/")
    }
}

/// The newest release published on `mirror`.
pub fn latest_version(mirror: &str) -> Result<u32, String> {
    let url = base(mirror);
    let listing = agent()
        .get(&url)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("cannot read {url}: {e}"))?;
    parse_latest(&listing).ok_or_else(|| format!("no HVSC archive found at {url}"))
}

/// The folder next to `root` that holds work in progress, named after `root` and `suffix`.
fn sibling(root: &Path, suffix: &str) -> PathBuf {
    let mut name = root
        .file_name()
        .map_or_else(|| "hvsc".into(), |n| n.to_owned());
    name.push(suffix);
    root.with_file_name(name)
}

/// True when `root` may be replaced: it doesn't exist, is empty, or is an HVSC.
fn replaceable(root: &Path) -> Result<bool, String> {
    if !root.exists() {
        return Ok(false);
    }
    let mut entries =
        fs::read_dir(root).map_err(|e| format!("cannot read {}: {e}", root.display()))?;
    if entries.next().is_none() {
        return Ok(true);
    }
    if ["DEMOS", "GAMES", "MUSICIANS"]
        .iter()
        .any(|d| root.join(d).is_dir())
    {
        Ok(true)
    } else {
        Err(format!(
            "{} is not empty and does not look like HVSC, refusing to replace it",
            root.display()
        ))
    }
}

/// Puts back the collection of an interrupted swap: `old` is the only copy when `root` is missing.
fn recover(root: &Path, old: &Path) -> Result<(), String> {
    if !root.exists() && old.exists() {
        fs::rename(old, root).map_err(|e| {
            format!(
                "cannot restore {} from {}: {e}",
                root.display(),
                old.display()
            )
        })?;
    }
    Ok(())
}

/// Replaces `root` by `staging` (`root` goes to `old` first when `exists`). `old` is deleted only once
/// `staging` is in place; when the swap and the rollback both fail, `old` is kept and named in the error.
fn swap(root: &Path, staging: &Path, old: &Path, exists: bool) -> Result<(), String> {
    if exists {
        fs::rename(root, old).map_err(|e| format!("cannot replace {}: {e}", root.display()))?;
    }
    if let Err(e) = fs::rename(staging, root) {
        let restored = if exists {
            fs::rename(old, root)
        } else {
            Ok(())
        };
        if let Err(restore) = restored {
            return Err(format!(
                "cannot move the new collection to {}: {e}; the old one could not be restored ({restore}) and is kept in {}",
                root.display(),
                old.display()
            ));
        }
        return Err(format!(
            "cannot move the new collection to {}: {e}",
            root.display()
        ));
    }
    if exists {
        let _ = fs::remove_dir_all(old);
    }
    Ok(())
}

/// Maps an archive entry name to a path below the collection: a leading `C64Music/` is
/// dropped, and anything that could leave the folder is rejected.
fn entry_path(name: &str) -> Result<Option<PathBuf>, String> {
    let mut parts = name.split('/').filter(|p| !p.is_empty());
    let mut out = PathBuf::new();
    for (i, part) in parts.by_ref().enumerate() {
        let safe = !part.contains(['\\', ':'])
            && matches!(
                Path::new(part).components().next(),
                Some(Component::Normal(_))
            );
        if !safe {
            return Err(format!("unsafe path in archive: {name}"));
        }
        if i == 0 && part == "C64Music" {
            continue;
        }
        out.push(part);
    }
    Ok((!out.as_os_str().is_empty()).then_some(out))
}

/// Compares the folder with the newest release without downloading it.
pub fn check(root: &Path, mirror: &str) -> Result<SyncSummary, String> {
    let latest = latest_version(mirror)?;
    let previous = local_version(root);
    Ok(SyncSummary {
        latest,
        previous,
        updated: behind(previous, latest),
        files: 0,
    })
}

/// What [`sync_hvsc`] would do, found without downloading anything but the release listing.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The newest release on the mirror.
    pub latest: u32,
    /// The release the folder is at, if it could be told.
    pub previous: Option<u32>,
    /// False when the folder already has the latest release (or a newer one).
    pub updated: bool,
}

/// Works out what [`sync_hvsc`] would do for the folder at `root`. Fails when the folder can't be replaced.
pub fn plan(root: &Path, mirror: &str) -> Result<Plan, String> {
    let latest = latest_version(mirror)?;
    let previous = local_version(root);
    replaceable(root)?;
    let updated = behind(previous, latest);
    Ok(Plan {
        latest,
        previous,
        updated,
    })
}

/// Makes the HVSC at `root` the newest release by downloading and unpacking the full archive. The folder is
/// replaced only when the new collection is complete and verified. Progress is reported to `ctl` as `(done, total)`.
pub fn sync_hvsc(root: &Path, mirror: &str, ctl: &Control) -> Result<SyncSummary, String> {
    recover(root, &sibling(root, ".sidfind-old"))?;
    let latest = latest_version(mirror)?;
    let previous = local_version(root);
    if !behind(previous, latest) {
        ctl.say(|| format!("HVSC is already at release {latest} or newer"));
        return Ok(SyncSummary {
            latest,
            previous,
            updated: false,
            files: 0,
        });
    }
    let exists = replaceable(root)?;
    let parent = root
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;

    let (archive, staging, old) = (
        sibling(root, ".sidfind-download.7z"),
        sibling(root, ".sidfind-new"),
        sibling(root, ".sidfind-old"),
    );
    let result = (|| -> Result<usize, String> {
        for dir in [&staging, &old] {
            let _ = fs::remove_dir_all(dir);
        }
        let url = format!("{}{}", base(mirror), archive_name(latest));
        ctl.say(|| format!("downloading {url}"));
        let size = download(&url, &archive, ctl)?;
        ctl.say(|| "unpacking...".into());
        let files = unpack(&archive, &staging, size, ctl)?;
        if !staging.join("DOCUMENTS").is_dir() && !staging.join("MUSICIANS").is_dir() {
            return Err("the archive does not contain an HVSC collection".into());
        }
        ctl.say(|| "verifying the files...".into());
        songlengths::verify(&staging, ctl)?;
        // HVSC no longer ships the old-format Songlengths.txt (since release 71); players that need it
        // regenerate it after every update (see `Songlengths.faq`)
        songlengths::write(&staging, ctl)?;
        swap(root, &staging, &old, exists)?;
        Ok(files)
    })();
    let _ = fs::remove_file(&archive);
    let _ = fs::remove_dir_all(&staging);
    let files = result?;
    ctl.say(|| format!("HVSC is now at release {latest} ({files} files)"));
    Ok(SyncSummary {
        latest,
        previous,
        updated: true,
        files,
    })
}

/// Downloads `url` to `dest`; returns its size. Progress covers the first half of the bar.
fn download(url: &str, dest: &Path, ctl: &Control) -> Result<usize, String> {
    let mut response = agent()
        .get(url)
        .call()
        .map_err(|e| format!("cannot download {url}: {e}"))?;
    let size = response.body().content_length().unwrap_or(0) as usize;
    let mut reader = response.body_mut().as_reader();
    let mut file =
        fs::File::create(dest).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0;
    loop {
        if ctl.cancelled() {
            return Err(CANCELLED.into());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("download failed: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        done += n;
        if let Some(progress) = ctl.progress {
            progress(done, size * 2);
        }
    }
    if size != 0 && done != size {
        return Err(format!("download incomplete ({done} of {size} bytes)"));
    }
    Ok(done)
}

/// Unpacks `archive` into the new folder `dest`; returns the number of files. Progress covers
/// the second half of the bar, `size` being the archive size used for the first half.
fn unpack(archive: &Path, dest: &Path, size: usize, ctl: &Control) -> Result<usize, String> {
    let mut reader = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
        .map_err(|e| format!("cannot open the archive: {e}"))?;
    let entries = reader.archive().files.len().max(1);
    fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let (mut seen, mut files) = (0, 0);
    let mut buf = vec![0u8; 64 * 1024];
    let mut failure: Option<String> = None;
    let outcome = reader.for_each_entries(|entry, data| {
        let mut run = || -> Result<(), String> {
            seen += 1;
            if ctl.cancelled() {
                return Err(CANCELLED.into());
            }
            if let Some(progress) = ctl.progress {
                progress(size + size * seen / entries, size * 2);
            }
            let Some(rel) = entry_path(entry.name())? else {
                return Ok(());
            };
            let target = dest.join(rel);
            if entry.is_directory() {
                return fs::create_dir_all(&target)
                    .map_err(|e| format!("cannot create {}: {e}", target.display()));
            }
            if let Some(dir) = target.parent() {
                fs::create_dir_all(dir)
                    .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            }
            let mut out = fs::File::create(&target)
                .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
            loop {
                let n = data
                    .read(&mut buf)
                    .map_err(|e| format!("cannot unpack {}: {e}", entry.name()))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])
                    .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
            }
            files += 1;
            Ok(())
        };
        match run() {
            Ok(()) => Ok(true),
            Err(e) => {
                failure = Some(e);
                Ok(false) // stop
            }
        }
    });
    if let Some(e) = failure {
        return Err(e);
    }
    outcome.map_err(|e| format!("cannot unpack the archive: {e}"))?;
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn newest_release_comes_from_the_listing() {
        let html = r#"<a href="HVSC_9-all-of-them.7z">x</a> <a href="HVSC_85-all-of-them.7z">
            <a href="HVSC_Update_90.7z"> <a href="HVSC_86-all-of-them.rar"> <a href="HVSC_84-all-of-them.7z">"#;
        assert_eq!(parse_latest(html), Some(85));
        assert_eq!(parse_latest("nothing here"), None);
    }

    #[test]
    fn release_number_is_read_from_the_stub_file() {
        assert_eq!(
            parse_release("# stub for old updaters\nRelease 85\n"),
            Some(85)
        );
        assert_eq!(parse_release("garbage"), None);
    }

    #[test]
    fn archive_paths_are_confined_to_the_collection() {
        assert_eq!(
            entry_path("C64Music/DEMOS/a.sid").unwrap(),
            Some(PathBuf::from("DEMOS/a.sid"))
        );
        assert_eq!(
            entry_path("DEMOS/a.sid").unwrap(),
            Some(PathBuf::from("DEMOS/a.sid"))
        );
        assert_eq!(entry_path("C64Music/").unwrap(), None);
        for bad in [
            "../x",
            "a/../../x",
            "/etc/passwd/..",
            "C:/x",
            "a\\b",
            "a/./b",
        ] {
            assert!(entry_path(bad).is_err(), "{bad}");
        }
    }

    /// A one-file-per-call HTTP server on localhost, serving `(path, body)` pairs.
    fn serve(routes: Vec<(String, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/HVSC/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                reader.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let body = routes
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, b)| b.clone());
                let mut out = &stream;
                let _ = match body {
                    Some(b) => write!(
                        out,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        b.len()
                    )
                    .and_then(|_| out.write_all(&b)),
                    None => write!(
                        out,
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                };
            }
        });
        url
    }

    fn temp(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sidfind-sync-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A tiny release 2 archive: a `C64Music` folder with a tune, the stub and a bad entry optionally.
    fn archive(dir: &Path) -> Vec<u8> {
        archive_with(dir, b"PSID")
    }

    /// Like [`archive`], with `sid` as the content of the tune (the manifest still lists the md5 of `PSID`).
    fn archive_with(dir: &Path, sid: &[u8]) -> Vec<u8> {
        let src = dir.join("src/C64Music");
        fs::create_dir_all(src.join("DOCUMENTS")).unwrap();
        fs::create_dir_all(src.join("MUSICIANS/A")).unwrap();
        fs::write(src.join("DOCUMENTS/hv_sids.txt"), "# stub\nRelease 2\n").unwrap();
        fs::write(src.join("MUSICIANS/A/one.sid"), sid).unwrap();
        // the manifest the sync verifies the unpacked files against (md5 of "PSID")
        fs::write(
            src.join("DOCUMENTS/Songlengths.md5"),
            "[Database]\n; /MUSICIANS/A/one.sid\n9620d37e66d471de17e685e1495d0fc2=1:00\n",
        )
        .unwrap();
        let out = dir.join("a.7z");
        sevenz_rust2::compress_to_path(dir.join("src"), &out).unwrap();
        fs::read(out).unwrap()
    }

    fn server(dir: &Path) -> String {
        serve(vec![
            (
                "/HVSC/".into(),
                b"<a href=\"HVSC_2-all-of-them.7z\">".to_vec(),
            ),
            ("/HVSC/HVSC_2-all-of-them.7z".into(), archive(dir)),
        ])
    }

    #[test]
    fn syncs_a_missing_and_an_old_collection_and_then_does_nothing() {
        let dir = temp("flow");
        let mirror = server(&dir);
        let root = dir.join("hvsc");

        let first = sync_hvsc(&root, &mirror, &Control::default()).unwrap();
        assert_eq!(
            (first.latest, first.previous, first.updated, first.files),
            (2, None, true, 3)
        );
        assert!(root.join("MUSICIANS/A/one.sid").is_file());
        assert_eq!(local_version(&root), Some(2));

        let again = sync_hvsc(&root, &mirror, &Control::default()).unwrap();
        assert!(!again.updated);

        // an older collection is replaced, files that are gone from HVSC disappear
        fs::write(root.join("DOCUMENTS/hv_sids.txt"), "Release 1\n").unwrap();
        fs::write(root.join("MUSICIANS/A/removed.sid"), b"x").unwrap();
        let update = sync_hvsc(&root, &mirror, &Control::default()).unwrap();
        assert_eq!((update.previous, update.updated), (Some(1), true));
        assert!(!root.join("MUSICIANS/A/removed.sid").exists());

        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.contains("sidfind-")),
            "leftovers: {names:?}"
        );
        assert!(!check(&root, &mirror).unwrap().updated);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn plan_says_what_a_sync_would_do() {
        let dir = temp("plan");
        let mirror = server(&dir);
        let root = dir.join("hvsc");
        let before = plan(&root, &mirror).unwrap();
        assert_eq!(
            (before.latest, before.previous, before.updated),
            (2, None, true)
        );
        sync_hvsc(&root, &mirror, &Control::default()).unwrap();
        let after = plan(&root, &mirror).unwrap();
        assert_eq!((after.previous, after.updated), (Some(2), false));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_to_replace_a_folder_that_is_not_hvsc() {
        let dir = temp("foreign");
        let mirror = server(&dir);
        let root = dir.join("documents");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("thesis.txt"), b"precious").unwrap();
        assert!(
            sync_hvsc(&root, &mirror, &Control::default())
                .unwrap_err()
                .contains("does not look like HVSC")
        );
        assert!(root.join("thesis.txt").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cancelled_sync_keeps_the_old_collection() {
        let dir = temp("cancel");
        let mirror = server(&dir);
        let root = dir.join("hvsc");
        fs::create_dir_all(root.join("DEMOS")).unwrap();
        fs::write(root.join("DEMOS/keep.sid"), b"x").unwrap();
        let cancel = AtomicBool::new(true);
        let ctl = Control {
            cancel: Some(&cancel),
            ..Control::default()
        };
        assert_eq!(sync_hvsc(&root, &mirror, &ctl).unwrap_err(), CANCELLED);
        assert!(root.join("DEMOS/keep.sid").exists());
        cancel.store(false, Ordering::Relaxed);
        assert!(sync_hvsc(&root, &mirror, &ctl).is_ok());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_an_older_or_unknown_folder_is_behind() {
        assert!(behind(None, 5));
        assert!(behind(Some(4), 5));
        assert!(!behind(Some(5), 5));
        assert!(!behind(Some(6), 5));
    }

    #[test]
    fn a_folder_newer_than_the_mirror_is_left_alone() {
        let dir = temp("newer");
        let mirror = server(&dir);
        let root = dir.join("hvsc");
        fs::create_dir_all(root.join("DOCUMENTS")).unwrap();
        fs::write(root.join("DOCUMENTS/hv_sids.txt"), "Release 9\n").unwrap();
        fs::create_dir_all(root.join("DEMOS")).unwrap();
        let summary = sync_hvsc(&root, &mirror, &Control::default()).unwrap();
        assert!(!summary.updated);
        assert_eq!(local_version(&root), Some(9));
        assert!(!plan(&root, &mirror).unwrap().updated);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn swap_replaces_the_folder_and_removes_the_old_one() {
        let dir = temp("swap");
        let (root, staging, old) = (dir.join("r"), dir.join("s"), dir.join("o"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(root.join("a"), b"old").unwrap();
        fs::write(staging.join("a"), b"new").unwrap();
        swap(&root, &staging, &old, true).unwrap();
        assert_eq!(fs::read(root.join("a")).unwrap(), b"new");
        assert!(!old.exists() && !staging.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_swap_puts_the_old_folder_back() {
        let dir = temp("swap-fail");
        let (root, staging, old) = (dir.join("r"), dir.join("missing"), dir.join("o"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a"), b"old").unwrap();
        assert!(swap(&root, &staging, &old, true).is_err());
        assert_eq!(fs::read(root.join("a")).unwrap(), b"old");
        assert!(!old.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_interrupted_swap_is_recovered_not_deleted() {
        let dir = temp("recover");
        let mirror = server(&dir);
        let root = dir.join("hvsc");
        // a crash between the two renames: the collection only exists as `.sidfind-old`
        let old = sibling(&root, ".sidfind-old");
        fs::create_dir_all(old.join("DEMOS")).unwrap();
        fs::write(old.join("DEMOS/keep.sid"), b"x").unwrap();
        fs::create_dir_all(old.join("DOCUMENTS")).unwrap();
        fs::write(old.join("DOCUMENTS/hv_sids.txt"), "Release 99\n").unwrap();
        // newer than the mirror, so the sync itself changes nothing
        let summary = sync_hvsc(&root, &mirror, &Control::default()).unwrap();
        assert!(!summary.updated);
        assert!(root.join("DEMOS/keep.sid").exists());
        assert!(!old.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_download_that_fails_verification_keeps_the_old_collection() {
        let dir = temp("verify");
        let mirror = serve(vec![
            (
                "/HVSC/".into(),
                b"<a href=\"HVSC_2-all-of-them.7z\">".to_vec(),
            ),
            (
                "/HVSC/HVSC_2-all-of-them.7z".into(),
                archive_with(&dir, b"XXXX"),
            ),
        ]);
        let root = dir.join("hvsc");
        fs::create_dir_all(root.join("DEMOS")).unwrap();
        fs::write(root.join("DEMOS/keep.sid"), b"x").unwrap();
        let error = sync_hvsc(&root, &mirror, &Control::default()).unwrap_err();
        assert!(error.contains("verification failed"), "{error}");
        assert!(root.join("DEMOS/keep.sid").exists());
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.contains("sidfind-")),
            "leftovers: {names:?}"
        );
        let _ = fs::remove_dir_all(dir);
    }
}
