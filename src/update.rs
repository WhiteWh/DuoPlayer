//! Updates from the GitHub releases of the project.
//!
//! A release carries `DuoPlayer.exe` and `duo.exe` (the command line tool). Installing
//! downloads them next to the running exe as `*.new`, checks their SHA-256 against the release,
//! then swaps the files: Windows lets a running exe be renamed, so the current one becomes
//! `*.old` (removed at the next start) and the new one takes its name. The app restarts into it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use serde::Deserialize;

pub const REPO: &str = "WhiteWh/DuoPlayer";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MAIN_ASSET: &str = "DuoPlayer.exe";
pub const CLI_ASSET: &str = "duo.exe";
const SUMS_ASSET: &str = "SHA256SUMS.txt";

pub fn releases_page() -> String {
    format!("https://github.com/{REPO}/releases")
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    /// "sha256:<hex>", when GitHub provides it.
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub body: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn version(&self) -> &str {
        self.tag_name.trim_start_matches(['v', 'V'])
    }

    fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading { got: u64, total: u64 },
    /// Installed; takes effect on restart.
    Installed(Release),
    Failed(String),
}

/// Whether version `a` is newer than `b` ("1.10.0" > "1.9.2").
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.trim_start_matches(['v', 'V']).split(['.', '-']).map_while(|p| p.parse().ok()).collect() };
    parse(a) > parse(b)
}

/// The running version; debug builds can pretend to be older (`DUO_FAKE_VERSION`) to try updates.
pub fn current() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("DUO_FAKE_VERSION") {
        return v;
    }
    VERSION.to_owned()
}

pub fn latest() -> Result<Release, String> {
    // Debug builds: a release described by a local file (`DUO_UPDATE_RELEASE`).
    #[cfg(debug_assertions)]
    if let Ok(f) = std::env::var("DUO_UPDATE_RELEASE") {
        return serde_json::from_slice(&std::fs::read(f).map_err(|e| e.to_string())?).map_err(|e| e.to_string());
    }
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = crate::net::get(&url, "application/vnd.github+json", |_, _| true)?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

#[derive(Clone, Default)]
pub struct Updater {
    status: Arc<Mutex<Status>>,
    /// Whether this session checked on its own (then "up to date" is not worth showing).
    pub quiet: bool,
}

impl Updater {
    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, s: Status, ctx: &egui::Context) {
        if !matches!(s, Status::Downloading { .. }) {
            dlog!("update: {s:?}");
        }
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = s;
        ctx.request_repaint();
    }

    pub fn busy(&self) -> bool {
        matches!(self.status(), Status::Checking | Status::Downloading { .. })
    }

    pub fn check(&mut self, ctx: &egui::Context, quiet: bool) {
        if self.busy() || matches!(self.status(), Status::Installed(_)) {
            return;
        }
        self.quiet = quiet;
        self.set(Status::Checking, ctx);
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let s = match latest() {
                Ok(r) if newer(r.version(), &current()) => Status::Available(r),
                Ok(_) => Status::UpToDate,
                // No release published yet.
                Err(e) if e == "HTTP 404" => Status::UpToDate,
                Err(e) => Status::Failed(e),
            };
            me.set(s, &ctx);
        });
    }

    pub fn install(&self, release: Release, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        self.set(Status::Downloading { got: 0, total: 0 }, ctx);
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let s = match install(&release, |got, total| me.set(Status::Downloading { got, total }, &ctx)) {
                Ok(()) => Status::Installed(release),
                Err(e) => Status::Failed(e),
            };
            me.set(s, &ctx);
        });
    }
}

fn exe_dir() -> Result<(PathBuf, PathBuf), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("no folder")?.to_path_buf();
    Ok((exe, dir))
}

fn with_ext(p: &Path, ext: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

fn install(release: &Release, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    let (exe, dir) = exe_dir()?;
    let main = release.asset(MAIN_ASSET).ok_or("the release has no DuoPlayer.exe")?;
    let mut files = vec![(main, exe.clone())];
    if let Some(cli) = release.asset(CLI_ASSET) {
        files.push((cli, dir.join(CLI_ASSET)));
    }
    // Checksums: GitHub's own digest, else the release's checksum file.
    let sums = match release.asset(SUMS_ASSET) {
        Some(a) if files.iter().any(|(f, _)| f.digest.is_none()) => {
            String::from_utf8_lossy(&crate::net::get(&a.browser_download_url, "application/octet-stream", |_, _| true)?).into_owned()
        }
        _ => String::new(),
    };
    let total: u64 = files.iter().map(|(a, _)| a.size).sum();
    let mut done = 0u64;
    let mut staged = Vec::new();
    for (asset, target) in &files {
        let bytes = crate::net::get(&asset.browser_download_url, "application/octet-stream", |got, _| {
            progress(done + got, total);
            true
        })?;
        done += bytes.len() as u64;
        if bytes.len() as u64 != asset.size || !bytes.starts_with(b"MZ") {
            return Err(format!("{}: damaged download", asset.name));
        }
        let want = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).map(str::to_owned).or_else(|| {
            sums.lines().find_map(|l| {
                let (hash, name) = l.split_once(char::is_whitespace)?;
                (name.trim().trim_start_matches('*').eq_ignore_ascii_case(&asset.name)).then(|| hash.to_owned())
            })
        });
        match want {
            Some(h) if h.eq_ignore_ascii_case(&hex(&sha256(&bytes))) => {}
            Some(_) => return Err(format!("{}: checksum does not match", asset.name)),
            None => return Err(format!("{}: the release has no checksum", asset.name)),
        }
        let new = with_ext(target, ".new");
        std::fs::write(&new, &bytes).map_err(|e| format!("{}: {e}", dir.display()))?;
        staged.push((new, target.clone()));
    }
    // Swap: target → .old, .new → target; undo on failure.
    let mut swapped: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (new, target) in &staged {
        let old = with_ext(target, ".old");
        let _ = std::fs::remove_file(&old);
        let had = target.exists();
        let r = (|| {
            if had {
                std::fs::rename(target, &old)?;
            }
            std::fs::rename(new, target)
        })();
        if let Err(e) = r {
            if had && !target.exists() {
                let _ = std::fs::rename(&old, target);
            }
            for (old, target) in swapped.iter().rev() {
                let _ = std::fs::remove_file(target);
                let _ = std::fs::rename(old, target);
            }
            for (new, _) in &staged {
                let _ = std::fs::remove_file(new);
            }
            return Err(e.to_string());
        }
        swapped.push((old, target.clone()));
    }
    Ok(())
}

/// Removes what the last update left behind.
pub fn cleanup() {
    let Ok((exe, dir)) = exe_dir() else { return };
    for f in [exe, dir.join(CLI_ASSET)] {
        let _ = std::fs::remove_file(with_ext(&f, ".old"));
        let _ = std::fs::remove_file(with_ext(&f, ".new"));
    }
}

/// Starts the (new) exe with `args`.
pub fn restart(args: Vec<OsString>) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(args).spawn();
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 (FIPS 180-4).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
        0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
        0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
        0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
        0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
        0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_vectors() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha256(long)), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    }

    #[test]
    fn versions() {
        assert!(newer("1.2.0", "1.1.0"));
        assert!(newer("v1.10.0", "1.9.9"));
        assert!(!newer("1.2.0", "1.2.0"));
        assert!(!newer("1.1.9", "1.2.0"));
    }
}
