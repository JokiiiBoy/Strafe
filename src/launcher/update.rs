//! Finding, downloading and installing new releases from GitHub.
//!
//! The launcher is the game exe itself (`strafe --launcher`), so the version
//! that's running is the version that's installed.

use anyhow::{bail, ensure, Context as _, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Where releases are published.
pub const REPO: &str = "JokiiiBoy/Strafe";

/// The version of this exe (= the installed game).
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// The download for this platform ends with this.
#[cfg(windows)]
pub const ASSET_SUFFIX: &str = "-windows-x64.zip";
#[cfg(not(windows))]
pub const ASSET_SUFFIX: &str = "-linux-x86_64.tar.gz";

/// "v1.2.3" or "1.2.3" to (1, 2, 3).
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let s = s.split(['-', '+']).next()?;
    let mut it = s.split('.').map(|p| p.parse::<u32>().ok());
    let v = (it.next()??, it.next().unwrap_or(Some(0))?, it.next().unwrap_or(Some(0))?);
    Some(v)
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    matches!((parse_version(latest), parse_version(current)), (Some(l), Some(c)) if l > c)
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub asset: String,
    pub url: String,
    pub size: u64,
    /// Hex SHA-256 from GitHub, when it gives one.
    pub sha256: Option<String>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(10)).timeout_read(std::time::Duration::from_secs(30)).build()
}

/// Read GitHub's "latest release" answer.
pub fn parse_release(json: &str) -> Result<Release> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let tag = v["tag_name"].as_str().context("release has no tag")?;
    let assets = v["assets"].as_array().context("release has no files")?;
    let a = assets
        .iter()
        .find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(ASSET_SUFFIX)))
        .with_context(|| format!("release {tag} has no download for this system (*{ASSET_SUFFIX})"))?;
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: v["body"].as_str().unwrap_or("").replace('\r', ""),
        asset: a["name"].as_str().unwrap_or("").to_string(),
        url: a["browser_download_url"].as_str().context("download has no URL")?.to_string(),
        size: a["size"].as_u64().unwrap_or(0),
        sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_ascii_lowercase),
    })
}

pub fn latest() -> Result<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = agent()
        .get(&url)
        .set("User-Agent", "strafe-launcher")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => anyhow::anyhow!("no releases published yet"),
            ureq::Error::Status(403, _) => anyhow::anyhow!("GitHub rate limit hit, try again in a while"),
            e => anyhow::anyhow!("can't reach GitHub ({e})"),
        })?
        .into_string()?;
    parse_release(&body)
}

/// Download `rel` to `dest`, counting bytes into `progress`, and check its hash.
pub fn download(rel: &Release, dest: &Path, progress: &AtomicU64) -> Result<()> {
    let resp = agent().get(&rel.url).set("User-Agent", "strafe-launcher").call().map_err(|e| anyhow::anyhow!("download failed ({e})"))?;
    let mut reader = resp.into_reader();
    let mut file = fs::File::create(dest).with_context(|| format!("can't write {}", dest.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        total += n as u64;
        progress.store(total, Ordering::Relaxed);
    }
    file.flush()?;
    ensure!(rel.size == 0 || total == rel.size, "download was cut off ({total} of {} bytes)", rel.size);
    if let Some(want) = &rel.sha256 {
        let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        ensure!(&got == want, "download is damaged (checksum mismatch), try again");
    }
    Ok(())
}

/// Path inside the archive without its top folder; None for anything that
/// would land outside the install (absolute paths, "..").
fn strip_top(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    let p = Path::new(&name);
    let mut out = PathBuf::new();
    let mut top = true;
    for c in p.components() {
        match c {
            Component::Normal(_) if top => top = false,
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Unpack a release archive (.zip or .tar.gz) into `into`, dropping the top folder.
pub fn extract(archive: &Path, into: &Path) -> Result<()> {
    let _ = fs::remove_dir_all(into);
    fs::create_dir_all(into)?;
    let name = archive.to_string_lossy();
    if name.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(fs::File::open(archive)?)?;
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let Some(rel) = strip_top(f.name()) else { continue };
            let out = into.join(rel);
            if f.is_dir() {
                fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            std::io::copy(&mut f, &mut fs::File::create(&out)?)?;
        }
    } else if name.ends_with(".tar.gz") {
        let mut t = tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(archive)?));
        for entry in t.entries()? {
            let mut e = entry?;
            let path = e.path()?.to_string_lossy().into_owned();
            let Some(rel) = strip_top(&path) else { continue };
            let kind = e.header().entry_type();
            let out = into.join(rel);
            if kind.is_dir() {
                fs::create_dir_all(&out)?;
            } else if kind.is_file() {
                if let Some(parent) = out.parent() {
                    fs::create_dir_all(parent)?;
                }
                e.unpack(&out)?;
            }
        }
    } else {
        bail!("unknown archive type: {name}");
    }
    Ok(())
}

/// Files players may have edited: kept if they already exist.
fn keep_existing(rel: &Path) -> bool {
    matches!(rel.components().next(), Some(Component::Normal(s)) if s == "deploy" || s == "plugins" || s == "mods")
}

fn files(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            files(&p, base, out)?;
        } else {
            out.push(p.strip_prefix(base)?.to_path_buf());
        }
    }
    Ok(())
}

/// The running exe can't be overwritten on Windows, but it can be renamed:
/// move it aside first. Leftovers are removed by [`cleanup`].
fn old_name(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".old");
    PathBuf::from(s)
}

/// Copy the unpacked release over the install. Returns how many files changed.
pub fn apply(staged: &Path, install: &Path) -> Result<usize> {
    let mut list = Vec::new();
    files(staged, staged, &mut list)?;
    ensure!(list.iter().any(|p| p == Path::new(exe_name())), "the download doesn't contain {}", exe_name());
    let mut changed = 0;
    for rel in list {
        let (src, dst) = (staged.join(&rel), install.join(&rel));
        if dst.exists() && keep_existing(&rel) {
            continue;
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        if rel == Path::new(exe_name()) && dst.exists() {
            let old = old_name(&dst);
            let _ = fs::remove_file(&old);
            fs::rename(&dst, &old).with_context(|| format!("can't move {} aside", dst.display()))?;
        }
        if fs::rename(&src, &dst).is_err() {
            fs::copy(&src, &dst).with_context(|| format!("can't update {}", dst.display()))?;
        }
        #[cfg(unix)]
        if rel == Path::new(exe_name()) {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dst, fs::Permissions::from_mode(0o755))?;
        }
        changed += 1;
    }
    Ok(changed)
}

pub fn exe_name() -> &'static str {
    if cfg!(windows) {
        "strafe.exe"
    } else {
        "strafe"
    }
}

/// Folder the game is installed in (next to this exe), or why it can't update.
pub fn install_dir() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("exe has no folder")?.to_path_buf();
    // `cargo run` builds live in target/<profile>/: never overwrite those.
    if dir.join("../../Cargo.toml").exists() || dir.join("../../../Cargo.toml").exists() {
        bail!("development build: updates are off");
    }
    Ok(dir)
}

/// Remove what an earlier update left behind.
pub fn cleanup(install: &Path) {
    let _ = fs::remove_file(old_name(&install.join(exe_name())));
    let _ = fs::remove_dir_all(install.join(".update"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.2.10"), Some((0, 2, 10)));
        assert_eq!(parse_version("1.4"), Some((1, 4, 0)));
        assert_eq!(parse_version("1.0.0-beta"), Some((1, 0, 0)));
        assert_eq!(parse_version("latest"), None);
        assert!(is_newer("v0.2.10", "0.2.9"));
        assert!(!is_newer("v0.2.2", "0.2.2"));
        assert!(!is_newer("v0.1.9", "0.2.0"));
        assert!(!is_newer("nonsense", "0.2.0"));
    }

    #[test]
    fn reads_github_release() {
        let json = format!(
            r#"{{"tag_name":"v9.1.0","body":"new map\r\nfixes","assets":[
                {{"name":"strafe-9.1.0-other.bin","browser_download_url":"https://x/other","size":1}},
                {{"name":"strafe-9.1.0{ASSET_SUFFIX}","browser_download_url":"https://x/mine","size":1234,"digest":"sha256:ABCD"}}]}}"#
        );
        let r = parse_release(&json).unwrap();
        assert_eq!(r.version, "9.1.0");
        assert_eq!(r.url, "https://x/mine");
        assert_eq!(r.size, 1234);
        assert_eq!(r.sha256.as_deref(), Some("abcd"));
        assert_eq!(r.notes, "new map\nfixes");
        assert!(parse_release(r#"{"tag_name":"v1.0.0","assets":[]}"#).is_err());
    }

    #[test]
    fn archive_paths_stay_inside() {
        assert_eq!(strip_top("strafe-1.0/maps/a.map"), Some(PathBuf::from("maps/a.map")));
        assert_eq!(strip_top("strafe-1.0\\strafe.exe"), Some(PathBuf::from("strafe.exe")));
        assert_eq!(strip_top("./strafe-1.0/README.md"), Some(PathBuf::from("README.md")));
        assert_eq!(strip_top("strafe-1.0/"), None);
        assert_eq!(strip_top("strafe-1.0/../../etc/passwd"), None);
        assert_eq!(strip_top("/etc/passwd"), None);
    }

    #[test]
    fn unpack_and_apply_keeps_player_edits() {
        let root = std::env::temp_dir().join(format!("strafe-update-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (install, staged) = (root.join("install"), root.join("staged"));
        fs::create_dir_all(install.join("deploy")).unwrap();
        fs::write(install.join(exe_name()), "old exe").unwrap();
        fs::write(install.join("deploy/server.cfg"), "my edits").unwrap();

        // Build a release archive the way packaging does (top folder inside).
        let archive = root.join(format!("strafe-9.9.9{ASSET_SUFFIX}"));
        let top = "strafe-9.9.9";
        let entries = [(format!("{top}/{}", exe_name()), "new exe"), (format!("{top}/deploy/server.cfg"), "stock"), (format!("{top}/maps/new.map"), "map")];
        if ASSET_SUFFIX.ends_with(".zip") {
            let mut z = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            for (n, body) in &entries {
                z.start_file(n.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        } else {
            let gz = flate2::write::GzEncoder::new(fs::File::create(&archive).unwrap(), flate2::Compression::fast());
            let mut t = tar::Builder::new(gz);
            for (n, body) in &entries {
                let mut h = tar::Header::new_gnu();
                h.set_size(body.len() as u64);
                h.set_mode(0o644);
                h.set_cksum();
                t.append_data(&mut h, n, body.as_bytes()).unwrap();
            }
            t.into_inner().unwrap().finish().unwrap();
        }

        extract(&archive, &staged).unwrap();
        assert_eq!(apply(&staged, &install).unwrap(), 2);
        assert_eq!(fs::read_to_string(install.join(exe_name())).unwrap(), "new exe");
        assert_eq!(fs::read_to_string(old_name(&install.join(exe_name()))).unwrap(), "old exe");
        assert_eq!(fs::read_to_string(install.join("deploy/server.cfg")).unwrap(), "my edits");
        assert_eq!(fs::read_to_string(install.join("maps/new.map")).unwrap(), "map");
        cleanup(&install);
        assert!(!old_name(&install.join(exe_name())).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
