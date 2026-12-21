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
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{CANCELLED, Control};
use crate::songlengths;

/// The API that names the newest release and where its full archive is, as JSON
/// (`{"version": 85, "complete": {"url": "..."}, ...}`). A mirror given to [`sync_hvsc`] replaces that location.
pub const VERSION_API: &str = "https://hvsc.de/api/v2/version/";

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

/// The newest release and where its full archive is.
#[derive(Clone, Debug, PartialEq)]
pub struct Latest {
    pub version: u32,
    /// The `.7z` archive of the whole collection.
    pub url: String,
}

/// The newest release named in the answer of [`VERSION_API`]: its `version` and `complete.url` fields.
fn parse_latest(json: &str) -> Option<Latest> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let url = value.get("complete")?.get("url")?.as_str()?;
    (url.starts_with("https://") || url.starts_with("http://")).then_some(())?;
    Some(Latest {
        version: u32::try_from(value.get("version")?.as_u64()?).ok()?,
        url: url.to_string(),
    })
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

/// The newest release, as the version API at `api` names it.
pub fn latest_version(api: &str) -> Result<Latest, String> {
    let body = agent()
        .get(api)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("cannot read {api}: {e}"))?;
    parse_latest(&body).ok_or_else(|| format!("no HVSC version found at {api}"))
}

/// How long an answer of the version API is kept. HVSC publishes about twice a year.
pub const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Where the answer of the version API is kept between runs: the user's cache folder, in a `sidfind` subfolder
/// (`~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows, `$XDG_CACHE_HOME` or `~/.cache` elsewhere).
/// `None` when the system names none of those; the answer is then only kept while the program runs.
pub fn version_cache() -> Option<PathBuf> {
    Some(cache_folder()?.join(CACHE_FILE))
}

const CACHE_FILE: &str = "sidfind-hvsc-version.json";

fn cache_folder() -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Caches")
    } else if cfg!(windows) {
        env("LOCALAPPDATA").or_else(|| env("USERPROFILE").map(|h| h.join("AppData/Local")))?
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))?
    };
    Some(base.join("sidfind"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// True when an answer checked at `checked` may still be used at `now`. One dated after `now` (the clock was
/// set back) is not trusted.
fn is_fresh(checked: u64, now: u64) -> bool {
    checked <= now && now - checked < CACHE_TTL.as_secs()
}

/// The last answer of this run as `(api, checked, release)`. It keeps the API from being asked twice by a
/// long-running program (the GUI) when the cache file cannot be written.
static MEMO: Mutex<Option<(String, u64, Latest)>> = Mutex::new(None);

fn memo() -> std::sync::MutexGuard<'static, Option<(String, u64, Latest)>> {
    MEMO.lock().unwrap_or_else(|e| e.into_inner())
}

/// The release in `cache` for `api`, when it was checked less than [`CACHE_TTL`] before `now`.
fn cached_version(cache: &Path, api: &str, now: u64) -> Option<Latest> {
    let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(cache).ok()?).ok()?;
    if value.get("api")?.as_str()? != api || !is_fresh(value.get("checked")?.as_u64()?, now) {
        return None;
    }
    Some(Latest {
        version: u32::try_from(value.get("version")?.as_u64()?).ok()?,
        url: value.get("url")?.as_str()?.to_string(),
    })
}

/// Stores the answer in `cache` through a temporary file, so that a program reading it at the same time never
/// sees half of it.
fn store_version(cache: &Path, api: &str, now: u64, latest: &Latest) -> std::io::Result<()> {
    if let Some(parent) = cache.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut name = cache.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let temp = cache.with_file_name(name);
    let stored = serde_json::json!({
        "api": api, "checked": now, "version": latest.version, "url": latest.url
    });
    fs::write(&temp, stored.to_string())
        .and_then(|()| fs::rename(&temp, cache))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
}

/// The newest release, asking the version API at most once per [`CACHE_TTL`]. A fresh answer for `api` in
/// `cache` (or kept in memory by this run) is used; otherwise the API is asked and its answer is stored. A
/// cache that cannot be stored is reported to `ctl` and costs one more API call next time.
pub fn latest_version_cached(
    api: &str,
    cache: Option<&Path>,
    ctl: &Control,
) -> Result<Latest, String> {
    let now = now_secs();
    if let Some(latest) = cache.and_then(|c| cached_version(c, api, now)) {
        return Ok(latest);
    }
    if let Some((_, _, latest)) = memo()
        .as_ref()
        .filter(|(a, checked, _)| a == api && is_fresh(*checked, now))
    {
        return Ok(latest.clone());
    }
    let latest = latest_version(api)?;
    *memo() = Some((api.to_string(), now, latest.clone()));
    if let Some(cache) = cache
        && let Err(e) = store_version(cache, api, now, &latest)
    {
        ctl.say(|| {
            format!(
                "cannot keep the HVSC version in {}: {e} (the version API will be asked again next time)",
                cache.display()
            )
        });
    }
    Ok(latest)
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
pub fn check(
    root: &Path,
    api: &str,
    cache: Option<&Path>,
    ctl: &Control,
) -> Result<SyncSummary, String> {
    let latest = latest_version_cached(api, cache, ctl)?.version;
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
    /// The newest release, as the version API names it.
    pub latest: u32,
    /// The release the folder is at, if it could be told.
    pub previous: Option<u32>,
    /// False when the folder already has the latest release (or a newer one).
    pub updated: bool,
}

/// Works out what [`sync_hvsc`] would do for the folder at `root`. Fails when the folder can't be replaced.
pub fn plan(root: &Path, api: &str, cache: Option<&Path>, ctl: &Control) -> Result<Plan, String> {
    let latest = latest_version_cached(api, cache, ctl)?.version;
    let previous = local_version(root);
    replaceable(root)?;
    let updated = behind(previous, latest);
    Ok(Plan {
        latest,
        previous,
        updated,
    })
}

/// Makes the HVSC at `root` the newest release by downloading and unpacking the full archive, from the location the
/// version API names or from `mirror`. The folder is
/// replaced only when the new collection is complete and verified. Progress is reported to `ctl` as `(done, total)`.
pub fn sync_hvsc(
    root: &Path,
    api: &str,
    cache: Option<&Path>,
    mirror: Option<&str>,
    ctl: &Control,
) -> Result<SyncSummary, String> {
    recover(root, &sibling(root, ".sidfind-old"))?;
    let release = latest_version_cached(api, cache, ctl)?;
    let latest = release.version;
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
        let url = mirror.map_or(release.url, |m| {
            format!("{}{}", base(m), archive_name(latest))
        });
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
    fn newest_release_comes_from_the_version_api() {
        let json = r#"{"version":85,"update":{"requiredVersion":84,"url":"x"},"complete":{"url":"https://m/HVSC_85-all-of-them.7z"}}"#;
        let latest = parse_latest(json).unwrap();
        assert_eq!(latest.version, 85);
        assert_eq!(latest.url, "https://m/HVSC_85-all-of-them.7z");
        assert_eq!(parse_latest(r#"{"requiredVersion":84}"#), None);
        assert_eq!(
            parse_latest(r#"{"version":"85","complete":{"url":"https://m/a.7z"}}"#),
            None
        );
        // no archive location, or one that is not a web address
        assert_eq!(parse_latest(r#"{"version":85}"#), None);
        assert_eq!(
            parse_latest(r#"{"version":85,"complete":{"url":"file:///etc/passwd"}}"#),
            None
        );
        assert_eq!(parse_latest("<a href=\"HVSC_85-all-of-them.7z\">"), None);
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

    /// A one-file-per-call HTTP server on localhost, serving the `(path, body)` pairs that `routes` makes from the origin. Returns the origin.
    fn serve(routes: impl FnOnce(&str) -> Vec<(String, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let routes = routes(&url);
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

    fn cached(api: &str, cache: Option<&Path>, ctl: &Control) -> Result<u32, String> {
        latest_version_cached(api, cache, ctl).map(|l| l.version)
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

    /// A server that names release 2 in its version API (its archive at `/HVSC/`) and serves `archive`.
    /// Returns the version API URL and the cache file.
    fn server_with(dir: &Path, archive: Vec<u8>) -> (String, PathBuf) {
        let origin = serve(|origin| {
            let body = format!(
                r#"{{"version":2,"complete":{{"url":"{origin}/HVSC/HVSC_2-all-of-them.7z"}}}}"#
            );
            vec![
                ("/api/v2/version/".into(), body.into_bytes()),
                ("/HVSC/HVSC_2-all-of-them.7z".into(), archive),
            ]
        });
        (
            format!("{origin}/api/v2/version/"),
            dir.join("version.json"),
        )
    }

    fn server(dir: &Path) -> (String, PathBuf) {
        server_with(dir, archive(dir))
    }

    #[test]
    fn syncs_a_missing_and_an_old_collection_and_then_does_nothing() {
        let dir = temp("flow");
        let (api, cache) = server(&dir);
        let root = dir.join("hvsc");

        let first = sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap();
        assert_eq!(
            (first.latest, first.previous, first.updated, first.files),
            (2, None, true, 3)
        );
        assert!(root.join("MUSICIANS/A/one.sid").is_file());
        assert_eq!(local_version(&root), Some(2));

        let again = sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap();
        assert!(!again.updated);

        // an older collection is replaced, files that are gone from HVSC disappear
        fs::write(root.join("DOCUMENTS/hv_sids.txt"), "Release 1\n").unwrap();
        fs::write(root.join("MUSICIANS/A/removed.sid"), b"x").unwrap();
        let update = sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap();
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
        assert!(
            !check(&root, &api, Some(&cache), &Control::default())
                .unwrap()
                .updated
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn plan_says_what_a_sync_would_do() {
        let dir = temp("plan");
        let (api, cache) = server(&dir);
        let root = dir.join("hvsc");
        let before = plan(&root, &api, Some(&cache), &Control::default()).unwrap();
        assert_eq!(
            (before.latest, before.previous, before.updated),
            (2, None, true)
        );
        sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap();
        let after = plan(&root, &api, Some(&cache), &Control::default()).unwrap();
        assert_eq!((after.previous, after.updated), (Some(2), false));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_to_replace_a_folder_that_is_not_hvsc() {
        let dir = temp("foreign");
        let (api, cache) = server(&dir);
        let root = dir.join("documents");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("thesis.txt"), b"precious").unwrap();
        assert!(
            sync_hvsc(&root, &api, Some(&cache), None, &Control::default())
                .unwrap_err()
                .contains("does not look like HVSC")
        );
        assert!(root.join("thesis.txt").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cancelled_sync_keeps_the_old_collection() {
        let dir = temp("cancel");
        let (api, cache) = server(&dir);
        let root = dir.join("hvsc");
        fs::create_dir_all(root.join("DEMOS")).unwrap();
        fs::write(root.join("DEMOS/keep.sid"), b"x").unwrap();
        let cancel = AtomicBool::new(true);
        let ctl = Control {
            cancel: Some(&cancel),
            ..Control::default()
        };
        assert_eq!(
            sync_hvsc(&root, &api, Some(&cache), None, &ctl).unwrap_err(),
            CANCELLED
        );
        assert!(root.join("DEMOS/keep.sid").exists());
        cancel.store(false, Ordering::Relaxed);
        assert!(sync_hvsc(&root, &api, Some(&cache), None, &ctl).is_ok());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_version_answer_is_cached_for_a_day_per_api() {
        let dir = temp("cache");
        let (api, cache) = server(&dir);
        let now = now_secs();
        let write = |api: &str, checked: u64, version: u32| {
            *memo() = None;
            fs::write(
                &cache,
                serde_json::json!({"api": api, "checked": checked, "version": version, "url": "http://x/a.7z"})
                    .to_string(),
            )
            .unwrap();
        };
        let stored = |cache: &Path| -> serde_json::Value {
            serde_json::from_str(&fs::read_to_string(cache).unwrap()).unwrap()
        };

        // nothing cached yet: the API is asked (it names 2) and the answer is stored
        assert_eq!(cached(&api, Some(&cache), &Control::default()), Ok(2));
        assert_eq!(stored(&cache)["version"], 2);

        // a fresh answer is used without asking the API
        write(&api, now - 60, 7);
        assert_eq!(cached(&api, Some(&cache), &Control::default()), Ok(7));

        // an answer older than the TTL is asked again and replaced
        write(&api, now - CACHE_TTL.as_secs(), 7);
        assert_eq!(cached(&api, Some(&cache), &Control::default()), Ok(2));
        assert_eq!(stored(&cache)["version"], 2);

        // an answer for another API is not used
        write("http://elsewhere/api/v2/version/", now, 7);
        assert_eq!(cached(&api, Some(&cache), &Control::default()), Ok(2));

        // an answer dated in the future (the clock was set back) is not trusted
        write(&api, now + 3600, 7);
        assert_eq!(cached(&api, Some(&cache), &Control::default()), Ok(2));

        // a damaged cache file is ignored
        fs::write(&cache, "{not json").unwrap();
        assert_eq!(cached(&api, Some(&cache), &Control::default()), Ok(2));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cache_that_cannot_be_written_is_reported_and_the_answer_kept_in_memory() {
        let dir = temp("nocache");
        let (api, _) = server(&dir);
        // the cache folder would have to be inside a file
        fs::write(dir.join("blocker"), b"x").unwrap();
        let cache = dir.join("blocker/version.json");
        let notes = Mutex::new(Vec::new());
        let notice = |m: &str| notes.lock().unwrap().push(m.to_string());
        let ctl = Control {
            notice: Some(&notice),
            ..Control::default()
        };
        assert_eq!(cached(&api, Some(&cache), &ctl), Ok(2));
        let notes = notes.into_inner().unwrap();
        assert!(
            notes.len() == 1 && notes[0].contains("cannot keep"),
            "{notes:?}"
        );

        // the memory answers while it is fresh, without asking the (here unreachable) API
        let dead = "http://127.0.0.1:1/api/v2/version/";
        let nine = Latest {
            version: 9,
            url: "http://x/a.7z".into(),
        };
        *memo() = Some((dead.into(), now_secs(), nine));
        assert_eq!(cached(dead, None, &Control::default()), Ok(9));
        *memo() = None;
        assert!(cached(dead, None, &Control::default()).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn storing_the_answer_leaves_no_temporary_file() {
        let dir = temp("atomic");
        let cache = dir.join("sub/version.json");
        let release = |version| Latest {
            version,
            url: "http://x/a.7z".into(),
        };
        store_version(&cache, "api", 5, &release(3)).unwrap();
        store_version(&cache, "api", 6, &release(4)).unwrap();
        let names: Vec<_> = fs::read_dir(dir.join("sub"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["version.json"]);
        assert_eq!(cached_version(&cache, "api", 7), Some(release(4)));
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
    fn a_mirror_replaces_the_archive_location_of_the_api() {
        let dir = temp("override");
        let archive = archive(&dir);
        let origin = serve(|origin| {
            // the API points at an archive that does not exist; only the mirror has it
            let body = format!(
                r#"{{"version":2,"complete":{{"url":"{origin}/gone/HVSC_2-all-of-them.7z"}}}}"#
            );
            vec![
                ("/api/v2/version/".into(), body.into_bytes()),
                ("/mine/HVSC_2-all-of-them.7z".into(), archive),
            ]
        });
        let api = format!("{origin}/api/v2/version/");
        let cache = dir.join("version.json");
        let root = dir.join("hvsc");
        let error = sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap_err();
        assert!(error.contains("gone"), "{error}");
        assert!(!root.exists());
        let mirror = format!("{origin}/mine");
        let ok = sync_hvsc(
            &root,
            &api,
            Some(&cache),
            Some(&mirror),
            &Control::default(),
        );
        assert_eq!(ok.unwrap().latest, 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_folder_newer_than_the_mirror_is_left_alone() {
        let dir = temp("newer");
        let (api, cache) = server(&dir);
        let root = dir.join("hvsc");
        fs::create_dir_all(root.join("DOCUMENTS")).unwrap();
        fs::write(root.join("DOCUMENTS/hv_sids.txt"), "Release 9\n").unwrap();
        fs::create_dir_all(root.join("DEMOS")).unwrap();
        let summary = sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap();
        assert!(!summary.updated);
        assert_eq!(local_version(&root), Some(9));
        assert!(
            !plan(&root, &api, Some(&cache), &Control::default())
                .unwrap()
                .updated
        );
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
        let (api, cache) = server(&dir);
        let root = dir.join("hvsc");
        // a crash between the two renames: the collection only exists as `.sidfind-old`
        let old = sibling(&root, ".sidfind-old");
        fs::create_dir_all(old.join("DEMOS")).unwrap();
        fs::write(old.join("DEMOS/keep.sid"), b"x").unwrap();
        fs::create_dir_all(old.join("DOCUMENTS")).unwrap();
        fs::write(old.join("DOCUMENTS/hv_sids.txt"), "Release 99\n").unwrap();
        // newer than the mirror, so the sync itself changes nothing
        let summary = sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap();
        assert!(!summary.updated);
        assert!(root.join("DEMOS/keep.sid").exists());
        assert!(!old.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_download_that_fails_verification_keeps_the_old_collection() {
        let dir = temp("verify");
        let (api, cache) = server_with(&dir, archive_with(&dir, b"XXXX"));
        let root = dir.join("hvsc");
        fs::create_dir_all(root.join("DEMOS")).unwrap();
        fs::write(root.join("DEMOS/keep.sid"), b"x").unwrap();
        let error = sync_hvsc(&root, &api, Some(&cache), None, &Control::default()).unwrap_err();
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
