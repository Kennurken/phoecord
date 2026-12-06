//! The supported Discord Phoenix build (task 2.4.22): download Discord's own package of the build
//! `signatures/discord.json` names ([`phoecord_loader::supported`]), check it, stage it, and move it
//! into Phoenix's folder while Discord is closed.
//!
//! - **Download** ([`download`]): Discord's `full.distro` in 4 MB ranges, with retries, progress and
//!   a cancel flag. The bytes go to `<data>/discord/<version>.distro.part`; a cancelled or broken
//!   download keeps that file and the next one resumes from its end (the bytes already there are
//!   hashed again). The size may never pass the manifest's, and the SHA-256 of the whole file must
//!   be the manifest's before anything is unpacked: a mismatch deletes the file.
//! - **Stage** ([`stage`]): the package is a brotli-compressed tar; its `files/` are unpacked into
//!   `<data>/discord/<version>`, regular files only, with every path checked to stay inside (an
//!   entry with `..`, a root or a drive refuses the whole package) and a cap on the unpacked size.
//! - **Apply** ([`apply`]): while Discord is closed, the staged files replace the installed ones,
//!   each old file moved aside first and every file put back if one move fails. A newer installed
//!   build is never replaced, and its staged download is removed, nothing more to do with it. An
//!   unreadable installed build could be a newer Discord, so it is not replaced either, but this
//!   is an error, not a quiet no-op: the staged download (hundreds of MB) is kept on disk for the
//!   next try instead of being thrown away over what may be a transient read failure. `phoecord
//!   launch` applies it before it starts Phoenix, and the app applies it at once when Discord is
//!   not running.
//!
//! The Discord build itself is never changed: PhoeCord installs exactly the package Discord's
//! servers sent, after its hash matched. Nothing downloaded is ever run here. The network is
//! behind [`Http`], so tests use a fake and never touch it.

use crate::pe_version;
use anyhow::{Result, anyhow, bail};
use phoecord_loader::supported::{self, Distro, Manifest};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// One range request.
pub const CHUNK: u64 = 4 << 20;
/// Tries per range before the download fails.
pub const RETRIES: u32 = 3;
/// The most the unpacked files may add up to (build 0.1.0.2498 unpacks to about 700 MB).
pub const MAX_UNPACKED: u64 = 4 << 30;
/// The most files a package may hold (0.1.0.2498 has 24).
pub const MAX_FILES: usize = 10_000;
/// The folder under PhoeCord's data folder that holds staged builds.
pub const DIR: &str = "discord";
/// What an old file is renamed to while the new one is moved in.
const OLD_SUFFIX: &str = ".phoecord-old";

/// Phoenix's executable names: build 2498's package 2.0.1 ships `Discord.exe`; later packages may
/// name it `DiscordDevelopment.exe` and say so in `discord-packaging.json`.
const CLIENTS: [&str; 2] = ["Discord.exe", "DiscordDevelopment.exe"];

/// The network: a small GET and a byte range. HTTPS only in the real one.
pub trait Http: Sync {
    /// The whole body, at most `limit` bytes.
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>>;
    /// Bytes `start..=end` of `url`.
    fn range(&self, url: &str, start: u64, end: u64) -> Result<Vec<u8>>;
}

/// The real network, through the same client as PhoeCord's own updates: `https://` only, no
/// redirects (Discord's download host answers ranges itself).
pub struct HttpRange;

impl HttpRange {
    fn agent(redirects: u32) -> ureq::Agent {
        ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(redirects)
            .timeout_global(Some(Duration::from_secs(120)))
            .user_agent(concat!("PhoeCord/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    }
}

impl Http for HttpRange {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let mut resp = HttpRange::agent(3)
            .get(url)
            .call()
            .map_err(|e| anyhow!("{url}: {e}"))?;
        resp.body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| anyhow!("{url}: {e}"))
    }

    fn range(&self, url: &str, start: u64, end: u64) -> Result<Vec<u8>> {
        if !supported::url_allowed(url) {
            bail!("not Discord's download host: {url}");
        }
        let mut resp = HttpRange::agent(0)
            .get(url)
            .header("Range", format!("bytes={start}-{end}"))
            .call()
            .map_err(|e| anyhow!("{e}"))?;
        // A server that ignores the range would send the whole file.
        if resp.status().as_u16() != 206 {
            bail!("the server answered {} to a range request", resp.status());
        }
        resp.body_mut()
            .with_config()
            .limit(end - start + 1)
            .read_to_vec()
            .map_err(|e| anyhow!("{e}"))
    }
}

/// The manifest from [`supported::MANIFEST_URL`], else the compiled-in one with why.
pub fn manifest(http: &dyn Http) -> (Manifest, Option<String>) {
    let fetched = http
        .get(supported::MANIFEST_URL, supported::MAX_MANIFEST)
        .and_then(|b| Manifest::parse(&b).map_err(Into::into));
    match fetched {
        Ok(m) => (m, None),
        Err(e) => (Manifest::builtin(), Some(format!("{e:#}"))),
    }
}

/// Why a download, a stage or an install stopped.
#[derive(Debug)]
pub enum Error {
    /// The cancel flag was set; the bytes so far are kept for the next try.
    Cancelled,
    /// The manifest's entry was refused.
    Refused(supported::Refused),
    /// The network failed after [`RETRIES`] tries.
    Network(String),
    /// The server sent something else than asked (an empty or too long answer).
    Server(String),
    /// The file is not the package the manifest names. It was deleted.
    HashMismatch,
    /// The disk is full.
    DiskFull,
    /// The package is not a readable brotli tar, or an entry would leave the folder.
    Unpack(String),
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Cancelled => f.write_str("cancelled"),
            Error::Refused(r) => r.fmt(f),
            Error::Network(e) => write!(f, "network: {e}"),
            Error::Server(e) => write!(f, "server: {e}"),
            Error::HashMismatch => f.write_str("the package's SHA-256 is not the manifest's"),
            Error::DiskFull => f.write_str("the disk is full"),
            Error::Unpack(e) => write!(f, "unpacking: {e}"),
            Error::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        if e.kind() == io::ErrorKind::StorageFull {
            Error::DiskFull
        } else {
            Error::Io(e.to_string())
        }
    }
}

/// Where a staged build goes: `<data>/discord`.
pub fn staging_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

/// What a running [`stage`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Downloading {
        done: u64,
        total: u64,
    },
    /// Downloaded and the hash matched.
    Unpacking,
}

/// Downloads `distro` into `dir` (resuming a `.part` file there), checks its size and SHA-256 and
/// returns the finished package's path. `retry_wait` is the pause between tries of one range.
pub fn download(
    http: &dyn Http,
    distro: &Distro,
    dir: &Path,
    cancel: &AtomicBool,
    retry_wait: Duration,
    progress: &mut dyn FnMut(u64),
) -> Result<PathBuf, Error> {
    distro.check().map_err(Error::Refused)?;
    fs::create_dir_all(dir)?;
    let part = dir.join(format!("{}.distro.part", distro.version));
    let done_path = dir.join(format!("{}.distro", distro.version));
    let mut hash = Sha256::new();
    let mut done = 0u64;
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&part)?;
    let have = file.metadata()?.len();
    if have > distro.size {
        file.set_len(0)?;
    } else if have > 0 {
        // Resume: the bytes already there count towards the hash.
        let mut buf = vec![0u8; 1 << 20];
        let mut r = BufReader::new(&mut file);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            done += n as u64;
        }
    }
    file.seek(SeekFrom::Start(done))?;
    progress(done);
    while done < distro.size {
        if cancel.load(Ordering::Relaxed) {
            file.flush()?;
            return Err(Error::Cancelled);
        }
        let end = (done + CHUNK).min(distro.size) - 1;
        let mut tries = 0;
        let chunk = loop {
            tries += 1;
            match http.range(&distro.url, done, end) {
                Ok(c) => break c,
                Err(e) if tries >= RETRIES => return Err(Error::Network(format!("{e:#}"))),
                Err(_) => {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(Error::Cancelled);
                    }
                    std::thread::sleep(retry_wait);
                }
            }
        };
        let len = chunk.len() as u64;
        if len == 0 || done + len > end + 1 {
            return Err(Error::Server(format!("{len} bytes at {done}")));
        }
        hash.update(&chunk);
        file.write_all(&chunk)?;
        done += len;
        progress(done);
    }
    file.flush()?;
    file.sync_all()?;
    drop(file);
    if !hex(&hash.finalize()).eq_ignore_ascii_case(&distro.sha256) {
        let _ = fs::remove_file(&part);
        return Err(Error::HashMismatch);
    }
    fs::rename(&part, &done_path)?;
    Ok(done_path)
}

/// Unpacks the `files/` of `package` (a brotli-compressed tar) into `to`. Only regular files are
/// written; an entry under `files/` whose path is not plain names inside the folder refuses the
/// package. Entries outside `files/` (`delta_manifest.json`) are skipped.
pub fn unpack(package: &Path, to: &Path, cancel: &AtomicBool) -> Result<(), Error> {
    let reader =
        brotli_decompressor::Decompressor::new(BufReader::new(File::open(package)?), 1 << 16);
    let mut archive = tar::Archive::new(reader);
    fs::create_dir_all(to)?;
    let mut total = 0u64;
    let mut count = 0usize;
    let bad = |e: io::Error| match Error::from(e) {
        Error::Io(e) => Error::Unpack(e),
        other => other,
    };
    for entry in archive.entries().map_err(bad)? {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let mut entry = entry.map_err(bad)?;
        let path = entry.path().map_err(bad)?.into_owned();
        let Some(rel) = under_files(&path)? else {
            continue;
        };
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() {
            return Err(Error::Unpack(format!(
                "{} is not a regular file",
                path.display()
            )));
        }
        count += 1;
        let size = entry.header().size().map_err(bad)?;
        total = total.saturating_add(size);
        if count > MAX_FILES || total > MAX_UNPACKED {
            return Err(Error::Unpack("the package unpacks too large".into()));
        }
        let dest = to.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&dest)?;
        let copied = io::copy(&mut (&mut entry).take(size), &mut out).map_err(bad)?;
        if copied != size {
            return Err(Error::Unpack(format!("{} is cut short", path.display())));
        }
    }
    Ok(())
}

/// The part of a tar path under `files/`: `None` for other entries, an error for a path under
/// `files/` that is not plain names (`..`, a root, a drive).
fn under_files(path: &Path) -> Result<Option<PathBuf>, Error> {
    let mut parts = path
        .components()
        .filter(|c| !matches!(c, Component::CurDir));
    if parts.next() != Some(Component::Normal("files".as_ref())) {
        if path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(Error::Unpack(format!("unsafe path {}", path.display())));
        }
        return Ok(None);
    }
    let mut rel = PathBuf::new();
    for c in parts {
        match c {
            Component::Normal(n) => {
                // A Windows path inside the name (`a\..\b`, `C:x`) would be split later.
                let s = n.to_string_lossy();
                if s.contains(['\\', ':']) {
                    return Err(Error::Unpack(format!("unsafe path {}", path.display())));
                }
                rel.push(n);
            }
            _ => return Err(Error::Unpack(format!("unsafe path {}", path.display()))),
        }
    }
    Ok((!rel.as_os_str().is_empty()).then_some(rel))
}

/// Downloads, checks and unpacks `distro` into `<data>/discord/<version>`, then removes the package
/// and any other staged build. A cancel keeps the partial download (and the build staged before).
pub fn stage(
    http: &dyn Http,
    distro: &Distro,
    data_dir: &Path,
    cancel: &AtomicBool,
    retry_wait: Duration,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, Error> {
    let dir = staging_dir(data_dir);
    let total = distro.size;
    let package = download(http, distro, &dir, cancel, retry_wait, &mut |done| {
        progress(Progress::Downloading { done, total })
    })?;
    progress(Progress::Unpacking);
    let partial = dir.join(format!("{}.unpacking", distro.version));
    let ready = dir.join(&distro.version);
    let _ = fs::remove_dir_all(&partial);
    let unpacked = unpack(&package, &partial, cancel).and_then(|()| {
        let _ = fs::remove_dir_all(&ready);
        fs::rename(&partial, &ready).map_err(Error::from)
    });
    let _ = fs::remove_file(&package);
    if let Err(e) = unpacked {
        let _ = fs::remove_dir_all(&partial);
        return Err(e);
    }
    // Older staged builds and leftovers of other versions.
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path != ready {
            let _ = fs::remove_dir_all(&path).or_else(|_| fs::remove_file(&path));
        }
    }
    Ok(ready)
}

/// The newest complete staged build: `(version, folder)`.
pub fn staged(data_dir: &Path) -> Option<(String, PathBuf)> {
    fs::read_dir(staging_dir(data_dir))
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            Some((supported::parts(&name)?, name, e.path()))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, v, p)| (v, p))
}

/// How far a download got: the bytes of a `.part` for `version`, for "resume" in the app.
pub fn partial_bytes(data_dir: &Path, version: &str) -> u64 {
    fs::metadata(staging_dir(data_dir).join(format!("{version}.distro.part")))
        .map(|m| m.len())
        .unwrap_or(0)
}

/// Removes everything staged or half-downloaded.
pub fn discard(data_dir: &Path) {
    let _ = fs::remove_dir_all(staging_dir(data_dir));
}

/// Phoenix's executable in `app`: the one `discord-packaging.json` names, else the higher version
/// of the known names.
pub fn client(app: &Path) -> Option<PathBuf> {
    packaged(app).or_else(|| {
        CLIENTS
            .iter()
            .map(|name| app.join(name))
            .filter(|exe| exe.is_file())
            .max_by_key(|exe| pe_version::file_version(exe).and_then(|v| supported::parts(&v)))
    })
}

/// The executable `discord-packaging.json` names, when it is a bare file name in `app`.
fn packaged(app: &Path) -> Option<PathBuf> {
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(app.join("discord-packaging.json")).ok()?).ok()?;
    let name = json.get("runtime_executable")?.as_str()?;
    let exe = app.join(name);
    (Path::new(name).file_name() == Some(name.as_ref()) && exe.is_file()).then_some(exe)
}

/// Whether `exe` is running: Windows refuses to open a running image for writing. Nothing is
/// written. Elsewhere always `false`.
pub fn in_use(exe: &Path) -> bool {
    if !cfg!(windows) {
        return false;
    }
    match OpenOptions::new().append(true).open(exe) {
        Ok(_) => false,
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
        Err(e) => matches!(e.raw_os_error(), Some(32 | 33)),
    }
}

/// What [`apply`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// Nothing staged.
    Nothing,
    /// The staged build went in.
    Installed(String),
    /// Discord is running; the staged build waits for the next start.
    Running(String),
    /// The installed build is the same or newer: left alone, the staged one removed.
    Kept(String),
}

/// Moves the newest staged build into `app` when it is newer than the installed Phoenix, which
/// must be closed. A failed move puts every file back.
pub fn apply(data_dir: &Path, app: &Path) -> Result<Applied> {
    let Some((version, staged)) = staged(data_dir) else {
        return Ok(Applied::Nothing);
    };
    let wanted = supported::parts(&version).unwrap_or_default();
    let old = client(app);
    if old.as_deref().is_some_and(in_use) {
        return Ok(Applied::Running(version));
    }
    // An unreadable version could be a newer Discord, so it is never replaced; but that is an
    // error the caller must see, not silent success, and the staged download (hundreds of MB)
    // stays on disk for the next try instead of being thrown away over what may be a transient
    // read failure.
    let newer = match &old {
        None => true,
        Some(exe) => {
            let installed = pe_version::file_version(exe)
                .and_then(|v| supported::parts(&v))
                .ok_or_else(|| {
                    anyhow!(
                        "the installed Discord build's version could not be read; kept the \
                         staged {version} build to try again"
                    )
                })?;
            installed < wanted
        }
    };
    if !newer {
        let _ = fs::remove_dir_all(&staged);
        return Ok(Applied::Kept(version));
    }
    swap(&staged, app)?;
    // A renamed executable leaves the old one, which nothing updates.
    if let Some(old) = old
        && client(app).is_some_and(|new| new != old)
    {
        let _ = fs::remove_file(old);
    }
    let _ = fs::remove_dir_all(&staged);
    Ok(Applied::Installed(version))
}

fn swap(staged: &Path, app: &Path) -> Result<()> {
    let mut files = Vec::new();
    walk(staged, Path::new(""), &mut files)?;
    // Each moved file, where it went, and the copy it moved aside.
    let mut moved = Vec::<(PathBuf, PathBuf, Option<PathBuf>)>::new();
    let result = files.iter().try_for_each(|rel| -> io::Result<()> {
        let from = staged.join(rel);
        let dest = app.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let old = if dest.is_file() {
            let mut old = dest.clone().into_os_string();
            old.push(OLD_SUFFIX);
            let old = PathBuf::from(old);
            let _ = fs::remove_file(&old);
            fs::rename(&dest, &old)?;
            Some(old)
        } else {
            None
        };
        if let Err(err) = fs::rename(&from, &dest) {
            if let Some(old) = &old {
                let _ = fs::rename(old, &dest);
            }
            return Err(err);
        }
        moved.push((from, dest, old));
        Ok(())
    });
    if let Err(err) = result {
        let mut stuck = Vec::new();
        for (from, dest, old) in moved.into_iter().rev() {
            let restored = fs::rename(&dest, &from)
                .and_then(|()| old.map_or(Ok(()), |old| fs::rename(old, &dest)));
            if restored.is_err() {
                stuck.push(dest.display().to_string());
            }
        }
        if !stuck.is_empty() {
            bail!(
                "the Discord build could not be installed ({err}) and these files could not be \
                 put back, so reinstall Discord: {}",
                stuck.join(", ")
            );
        }
        bail!("the Discord build could not be installed: {err}");
    }
    // A helper Discord left running keeps its old copy until it exits.
    for old in moved.into_iter().filter_map(|(_, _, old)| old) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

/// The files under `dir`, relative to it.
fn walk(dir: &Path, rel: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir.join(rel))? {
        let entry = entry?;
        let path = rel.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            walk(dir, &path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Serves `body` by ranges; can fail the first `fail` range calls, stop serving after
    /// `stop_after` calls (sets the cancel flag), and logs every range asked for.
    struct Fake {
        body: Vec<u8>,
        fail: Mutex<u32>,
        calls: Mutex<Vec<(u64, u64)>>,
        cancel_after: Option<(usize, &'static AtomicBool)>,
        short: bool,
    }

    impl Fake {
        fn new(body: Vec<u8>) -> Fake {
            Fake {
                body,
                fail: Mutex::new(0),
                calls: Mutex::new(Vec::new()),
                cancel_after: None,
                short: false,
            }
        }
    }

    impl Http for Fake {
        fn get(&self, _: &str, _: u64) -> Result<Vec<u8>> {
            bail!("offline")
        }
        fn range(&self, _: &str, start: u64, end: u64) -> Result<Vec<u8>> {
            let mut calls = self.calls.lock().unwrap();
            calls.push((start, end));
            if let Some((n, flag)) = self.cancel_after
                && calls.len() >= n
            {
                flag.store(true, Ordering::Relaxed);
            }
            let mut fail = self.fail.lock().unwrap();
            if *fail > 0 {
                *fail -= 1;
                bail!("connection reset");
            }
            if self.short {
                return Ok(self.body[start as usize..].to_vec());
            }
            let end = (end as usize).min(self.body.len() - 1);
            Ok(self.body[start as usize..=end].to_vec())
        }
    }

    fn sha(b: &[u8]) -> String {
        hex(&Sha256::digest(b))
    }

    fn distro(body: &[u8]) -> Distro {
        Distro {
            version: "0.1.0.2498".into(),
            url: "https://development.dl2.discordapp.net/distro/full.distro".into(),
            sha256: sha(body),
            size: body.len() as u64,
        }
    }

    fn body(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 % 251) as u8).collect()
    }

    #[test]
    fn downloads_in_ranges_and_checks_the_hash() {
        let t = tempfile::tempdir().unwrap();
        let b = body((CHUNK * 2 + 10) as usize);
        let http = Fake::new(b.clone());
        let mut seen = Vec::new();
        let no = AtomicBool::new(false);
        let p = download(
            &http,
            &distro(&b),
            t.path(),
            &no,
            Duration::ZERO,
            &mut |d| seen.push(d),
        )
        .unwrap();
        assert_eq!(fs::read(&p).unwrap(), b);
        assert_eq!(
            *http.calls.lock().unwrap(),
            vec![
                (0, CHUNK - 1),
                (CHUNK, 2 * CHUNK - 1),
                (2 * CHUNK, 2 * CHUNK + 9)
            ]
        );
        assert_eq!(seen, vec![0, CHUNK, 2 * CHUNK, 2 * CHUNK + 10]);
        assert!(!t.path().join("0.1.0.2498.distro.part").exists());
    }

    #[test]
    fn retries_a_range_then_gives_up() {
        let t = tempfile::tempdir().unwrap();
        let b = body(100);
        let no = AtomicBool::new(false);
        let http = Fake::new(b.clone());
        *http.fail.lock().unwrap() = RETRIES - 1;
        download(
            &http,
            &distro(&b),
            t.path(),
            &no,
            Duration::ZERO,
            &mut |_| {},
        )
        .unwrap();
        let http = Fake::new(b.clone());
        *http.fail.lock().unwrap() = RETRIES;
        let e = download(
            &http,
            &distro(&b),
            t.path(),
            &no,
            Duration::ZERO,
            &mut |_| {},
        );
        assert!(matches!(e, Err(Error::Network(_))), "{e:?}");
    }

    #[test]
    fn a_wrong_hash_deletes_the_file() {
        let t = tempfile::tempdir().unwrap();
        let b = body(100);
        let mut d = distro(&b);
        d.sha256 = sha(b"something else");
        let no = AtomicBool::new(false);
        let e = download(
            &Fake::new(b),
            &d,
            t.path(),
            &no,
            Duration::ZERO,
            &mut |_| {},
        );
        assert!(matches!(e, Err(Error::HashMismatch)));
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_server_sending_too_much_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let b = body((CHUNK + 5) as usize);
        let mut http = Fake::new(b.clone());
        http.short = true; // ignores the range end: sends everything from `start`
        let no = AtomicBool::new(false);
        let e = download(
            &http,
            &distro(&b),
            t.path(),
            &no,
            Duration::ZERO,
            &mut |_| {},
        );
        assert!(matches!(e, Err(Error::Server(_))), "{e:?}");
    }

    #[test]
    fn an_unsafe_entry_is_refused_before_any_request() {
        let t = tempfile::tempdir().unwrap();
        let b = body(10);
        let mut d = distro(&b);
        d.url = "https://example.com/full.distro".into();
        let http = Fake::new(b);
        let no = AtomicBool::new(false);
        let e = download(&http, &d, t.path(), &no, Duration::ZERO, &mut |_| {});
        assert!(matches!(e, Err(Error::Refused(_))));
        assert!(http.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn a_cancelled_download_resumes_where_it_stopped() {
        static CANCEL: AtomicBool = AtomicBool::new(false);
        let t = tempfile::tempdir().unwrap();
        let b = body((CHUNK * 3) as usize);
        let mut http = Fake::new(b.clone());
        http.cancel_after = Some((2, &CANCEL));
        let e = download(
            &http,
            &distro(&b),
            t.path(),
            &CANCEL,
            Duration::ZERO,
            &mut |_| {},
        );
        assert!(matches!(e, Err(Error::Cancelled)));
        let part = t.path().join("0.1.0.2498.distro.part");
        assert_eq!(fs::metadata(&part).unwrap().len(), 2 * CHUNK);
        CANCEL.store(false, Ordering::Relaxed);
        let http = Fake::new(b.clone());
        let mut first = None;
        let p = download(
            &http,
            &distro(&b),
            t.path(),
            &CANCEL,
            Duration::ZERO,
            &mut |d| {
                first.get_or_insert(d);
            },
        )
        .unwrap();
        assert_eq!(first, Some(2 * CHUNK));
        assert_eq!(
            *http.calls.lock().unwrap(),
            vec![(2 * CHUNK, 3 * CHUNK - 1)]
        );
        assert_eq!(fs::read(p).unwrap(), b);
    }

    #[test]
    fn a_corrupt_partial_download_fails_the_hash_and_starts_over_next_time() {
        let t = tempfile::tempdir().unwrap();
        let b = body(100);
        let part = t.path().join("0.1.0.2498.distro.part");
        fs::write(&part, vec![0u8; 40]).unwrap();
        let no = AtomicBool::new(false);
        let e = download(
            &Fake::new(b.clone()),
            &distro(&b),
            t.path(),
            &no,
            Duration::ZERO,
            &mut |_| {},
        );
        assert!(matches!(e, Err(Error::HashMismatch)));
        assert!(!part.exists());
        // Longer than the package: thrown away at once.
        fs::write(&part, vec![0u8; 200]).unwrap();
        download(
            &Fake::new(b.clone()),
            &distro(&b),
            t.path(),
            &no,
            Duration::ZERO,
            &mut |_| {},
        )
        .unwrap();
    }

    /// A brotli-compressed tar with `entries` (path, bytes); paths are written raw into the
    /// header so unsafe ones can be built.
    fn package(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, data) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_entry_type(tar::EntryType::Regular);
            let name = &mut h.as_old_mut().name;
            name[..path.len()].copy_from_slice(path.as_bytes());
            h.set_cksum();
            tar.append(&h, *data).unwrap();
        }
        let raw = tar.into_inner().unwrap();
        let mut out = Vec::new();
        brotli::BrotliCompress(&mut &raw[..], &mut out, &Default::default()).unwrap();
        out
    }

    #[test]
    fn unpacks_only_the_files_folder() {
        let t = tempfile::tempdir().unwrap();
        let pkg = t.path().join("p.distro");
        fs::write(
            &pkg,
            package(&[
                ("delta_manifest.json", b"{}"),
                ("files/Discord.exe", b"exe"),
                ("files/modules/a/b.dll", b"dll"),
            ]),
        )
        .unwrap();
        let out = t.path().join("out");
        unpack(&pkg, &out, &AtomicBool::new(false)).unwrap();
        assert_eq!(fs::read(out.join("Discord.exe")).unwrap(), b"exe");
        assert_eq!(fs::read(out.join("modules/a/b.dll")).unwrap(), b"dll");
        assert!(!out.join("delta_manifest.json").exists());
    }

    #[test]
    fn unpack_refuses_path_traversal() {
        for bad in [
            "files/../evil.exe",
            "files/a/../../evil.exe",
            "/files/evil.exe",
            "../files/evil.exe",
            "files/a\\..\\..\\evil.exe",
            "files/C:evil.exe",
        ] {
            let t = tempfile::tempdir().unwrap();
            let pkg = t.path().join("p.distro");
            fs::write(&pkg, package(&[("files/ok", b"1"), (bad, b"x")])).unwrap();
            let out = t.path().join("out");
            let e = unpack(&pkg, &out, &AtomicBool::new(false));
            assert!(matches!(e, Err(Error::Unpack(_))), "{bad}: {e:?}");
            assert!(!t.path().join("evil.exe").exists(), "{bad}");
        }
    }

    #[test]
    fn unpack_refuses_links_and_garbage() {
        let t = tempfile::tempdir().unwrap();
        let mut tar = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        tar.append_link(&mut h, "files/link", "/etc/passwd")
            .unwrap();
        let raw = tar.into_inner().unwrap();
        let mut out = Vec::new();
        brotli::BrotliCompress(&mut &raw[..], &mut out, &Default::default()).unwrap();
        let pkg = t.path().join("p.distro");
        fs::write(&pkg, out).unwrap();
        assert!(matches!(
            unpack(&pkg, &t.path().join("o"), &AtomicBool::new(false)),
            Err(Error::Unpack(_))
        ));
        fs::write(&pkg, b"not brotli at all").unwrap();
        assert!(unpack(&pkg, &t.path().join("o2"), &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn stage_then_apply_installs_a_newer_build_only() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let app = t.path().join("app");
        fs::create_dir_all(&app).unwrap();
        let new_exe = pe_version::fake_pe(Some((0, 1, 0, 2498)));
        let pkg = package(&[
            ("files/Discord.exe", &new_exe),
            ("files/modules/m.dll", b"new module"),
        ]);
        let d = distro(&pkg);
        let no = AtomicBool::new(false);
        let mut events = Vec::new();
        let ready = stage(
            &Fake::new(pkg.clone()),
            &d,
            &data,
            &no,
            Duration::ZERO,
            &mut |p| events.push(p),
        )
        .unwrap();
        assert_eq!(ready, staging_dir(&data).join("0.1.0.2498"));
        assert_eq!(events.last(), Some(&Progress::Unpacking));
        // Only the staged folder is left: no package, no `.part`.
        assert_eq!(fs::read_dir(staging_dir(&data)).unwrap().count(), 1);
        assert_eq!(staged(&data).map(|s| s.0).as_deref(), Some("0.1.0.2498"));

        // An older installed build is replaced; files the package lacks stay.
        fs::write(
            app.join("Discord.exe"),
            pe_version::fake_pe(Some((0, 1, 0, 2208))),
        )
        .unwrap();
        fs::write(app.join("version.dll"), b"phoecord loader").unwrap();
        assert_eq!(
            apply(&data, &app).unwrap(),
            Applied::Installed("0.1.0.2498".into())
        );
        assert_eq!(fs::read(app.join("Discord.exe")).unwrap(), new_exe);
        assert_eq!(fs::read(app.join("modules/m.dll")).unwrap(), b"new module");
        assert_eq!(
            fs::read(app.join("version.dll")).unwrap(),
            b"phoecord loader"
        );
        assert!(!app.join("Discord.exe.phoecord-old").exists());
        assert_eq!(staged(&data), None);
        assert_eq!(apply(&data, &app).unwrap(), Applied::Nothing);

        // A newer installed build is never downgraded, and its staged download is removed: there
        // is nothing more to do with it.
        stage(
            &Fake::new(pkg.clone()),
            &d,
            &data,
            &no,
            Duration::ZERO,
            &mut |_| {},
        )
        .unwrap();
        let exe = pe_version::fake_pe(Some((0, 1, 0, 3000)));
        fs::write(app.join("Discord.exe"), &exe).unwrap();
        assert_eq!(
            apply(&data, &app).unwrap(),
            Applied::Kept("0.1.0.2498".into())
        );
        assert_eq!(fs::read(app.join("Discord.exe")).unwrap(), exe);
        assert_eq!(staged(&data), None);

        // An unreadable installed build is never downgraded either, but unlike a confirmed newer
        // one, this is an error: the hundreds of MB just staged must not be thrown away over
        // what may be a transient read failure (follow-up of PR #295, ruling 2026-12-05).
        stage(
            &Fake::new(pkg.clone()),
            &d,
            &data,
            &no,
            Duration::ZERO,
            &mut |_| {},
        )
        .unwrap();
        let exe = pe_version::fake_pe(None);
        fs::write(app.join("Discord.exe"), &exe).unwrap();
        assert!(apply(&data, &app).is_err());
        assert_eq!(fs::read(app.join("Discord.exe")).unwrap(), exe);
        assert_eq!(staged(&data).map(|s| s.0).as_deref(), Some("0.1.0.2498"));
        // Retrying once the installed exe is readable again picks the staged build right back up.
        fs::write(
            app.join("Discord.exe"),
            pe_version::fake_pe(Some((0, 1, 0, 2208))),
        )
        .unwrap();
        assert_eq!(
            apply(&data, &app).unwrap(),
            Applied::Installed("0.1.0.2498".into())
        );
        assert_eq!(staged(&data), None);
    }

    #[test]
    fn a_failed_swap_puts_every_file_back() {
        let t = tempfile::tempdir().unwrap();
        let (staged_dir, app) = (t.path().join("staged"), t.path().join("app"));
        fs::create_dir_all(staged_dir.join("sub")).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(staged_dir.join("a.dll"), "new a").unwrap();
        fs::write(staged_dir.join("sub").join("b.dll"), "new b").unwrap();
        fs::write(app.join("a.dll"), "old a").unwrap();
        // `sub` is a file in the app folder, so `sub/b.dll` cannot be moved in.
        fs::write(app.join("sub"), "a file").unwrap();
        assert!(swap(&staged_dir, &app).is_err());
        assert_eq!(fs::read_to_string(app.join("a.dll")).unwrap(), "old a");
        assert_eq!(
            fs::read_to_string(staged_dir.join("a.dll")).unwrap(),
            "new a"
        );
        assert!(!app.join("a.dll.phoecord-old").exists());
    }

    #[test]
    fn finds_the_client_by_its_packaging_file() {
        let t = tempfile::tempdir().unwrap();
        let app = t.path();
        assert_eq!(client(app), None);
        fs::write(
            app.join("Discord.exe"),
            pe_version::fake_pe(Some((0, 1, 0, 1))),
        )
        .unwrap();
        fs::write(
            app.join("DiscordDevelopment.exe"),
            pe_version::fake_pe(Some((0, 1, 0, 2))),
        )
        .unwrap();
        assert_eq!(client(app), Some(app.join("DiscordDevelopment.exe")));
        fs::write(
            app.join("discord-packaging.json"),
            r#"{"runtime_executable": "Discord.exe"}"#,
        )
        .unwrap();
        assert_eq!(client(app), Some(app.join("Discord.exe")));
        fs::write(
            app.join("discord-packaging.json"),
            r#"{"runtime_executable": "..\\x.exe"}"#,
        )
        .unwrap();
        assert_eq!(client(app), Some(app.join("DiscordDevelopment.exe")));
    }

    #[test]
    fn the_manifest_falls_back_to_the_compiled_in_one() {
        let (m, why) = manifest(&Fake::new(Vec::new()));
        assert_eq!(m, Manifest::builtin());
        assert!(why.unwrap().contains("offline"));
        struct Bad;
        impl Http for Bad {
            fn get(&self, _: &str, _: u64) -> Result<Vec<u8>> {
                Ok(br#"{"desktop":{"windows":"x"}}"#.to_vec())
            }
            fn range(&self, _: &str, _: u64, _: u64) -> Result<Vec<u8>> {
                unreachable!()
            }
        }
        let (m, why) = manifest(&Bad);
        assert_eq!(m, Manifest::builtin());
        assert!(why.is_some());
    }
}
