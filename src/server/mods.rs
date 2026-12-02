//! Server mods: folders under `mods/` with maps, Lua game-mode scripts, a
//! `weapons.cfg` and client content (textures, sounds, models) that joining
//! players download automatically. See MODDING.md.
//!
//! ```text
//! mods/mymod/
//! ├── mod.cfg          name, author, version, description
//! ├── weapons.cfg      redefine weapon slots
//! ├── maps/*.map       extra maps (load by file name without .map)
//! ├── scripts/*.lua    server scripts (same API as plugins)
//! ├── textures/*.png   replace or add textures (file name = texture name)
//! ├── sounds/*.wav     replace sounds (file name = sound name)
//! └── models/*.obj     weapon models (+ .mtl for colors)
//! ```

use crate::shared::protocol::ContentInfo;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Largest single content file and total download size.
pub const MAX_FILE: usize = 4 * 1024 * 1024;
pub const MAX_TOTAL: usize = 32 * 1024 * 1024;
/// Bytes per download chunk (fits comfortably in one UDP packet).
pub const CHUNK: usize = 1024;

/// A file players download: its path inside the content (e.g. `textures/rust.png`).
#[derive(Clone)]
pub struct ContentFile {
    pub info: ContentInfo,
    pub data: Arc<Vec<u8>>,
}

/// Everything the enabled mods add.
#[derive(Default, Clone)]
pub struct ModSet {
    /// "name version" of each loaded mod.
    pub loaded: Vec<String>,
    /// Map name -> source.
    pub maps: Vec<(String, String)>,
    pub script_dirs: Vec<String>,
    /// Combined weapons.cfg of all mods ("" = vanilla weapons).
    pub weapons: String,
    pub content: Vec<ContentFile>,
}

/// FNV-1a: identifies content in the client's download cache.
pub fn content_hash(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

fn read_sorted(dir: &Path, ext: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| ext.iter().any(|e| x.eq_ignore_ascii_case(e))))
        .collect();
    files.sort();
    files
}

/// Safe content names: lowercase-ish letters, digits, `_-.` only.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) && !name.starts_with('.')
}

impl ModSet {
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty()
    }

    /// Load the named mods from `dir` (`["all"]` = every folder in it).
    pub fn load(dir: &str, names: &[String]) -> anyhow::Result<Self> {
        let mut set = ModSet::default();
        if names.is_empty() {
            return Ok(set);
        }
        let mut folders: Vec<PathBuf> = if names.iter().any(|n| n == "all") {
            let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
                .map_err(|e| anyhow::anyhow!("can't open mods folder {dir}: {e}"))?
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            v.sort();
            v
        } else {
            names.iter().map(|n| Path::new(dir).join(n)).collect()
        };
        folders.dedup();
        let mut total = 0usize;
        for folder in folders {
            anyhow::ensure!(folder.is_dir(), "mod folder {} not found", folder.display());
            let id = folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let (mut name, mut version) = (id.clone(), String::from("1"));
            if let Ok(text) = std::fs::read_to_string(folder.join("mod.cfg")) {
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once('=') {
                        match k.trim() {
                            "name" => name = v.trim().chars().take(32).collect(),
                            "version" => version = v.trim().chars().take(16).collect(),
                            _ => {}
                        }
                    }
                }
            }
            for path in read_sorted(&folder.join("maps"), &["map"]) {
                let map_name = path.file_stem().unwrap().to_string_lossy().to_ascii_lowercase();
                let src = std::fs::read_to_string(&path)?;
                crate::shared::map::Map::parse(&src).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                set.maps.retain(|(n, _)| *n != map_name);
                set.maps.push((map_name, src));
            }
            let scripts = folder.join("scripts");
            if scripts.is_dir() {
                set.script_dirs.push(scripts.to_string_lossy().to_string());
            }
            if let Ok(text) = std::fs::read_to_string(folder.join("weapons.cfg")) {
                set.weapons.push_str(&format!("# --- {id} ---\n{text}\n"));
            }
            for (sub, ext) in [("textures", &["png"][..]), ("sounds", &["wav"][..]), ("models", &["obj", "mtl"][..])] {
                for path in read_sorted(&folder.join(sub), ext) {
                    let file = path.file_name().unwrap().to_string_lossy().to_ascii_lowercase();
                    anyhow::ensure!(valid_name(&file), "{}: use letters, digits, - _ . in content file names", path.display());
                    let data = std::fs::read(&path)?;
                    anyhow::ensure!(data.len() <= MAX_FILE, "{}: larger than {} MB", path.display(), MAX_FILE >> 20);
                    let name = format!("{sub}/{file}");
                    set.content.retain(|c| c.info.name != name);
                    let info = ContentInfo { name, size: data.len() as u32, hash: content_hash(&data) };
                    set.content.push(ContentFile { info, data: Arc::new(data) });
                }
            }
            set.loaded.push(format!("{name} {version}"));
        }
        for c in &set.content {
            total += c.data.len();
        }
        anyhow::ensure!(total <= MAX_TOTAL, "mod content is {} MB; the limit is {} MB", total >> 20, MAX_TOTAL >> 20);
        anyhow::ensure!(set.content.len() <= u16::MAX as usize, "too many content files");
        // Fail early on a bad weapons.cfg instead of when players join.
        crate::shared::weapons::parse_weapon_table(&set.weapons)?;
        Ok(set)
    }

    /// Source of a map from a mod, by name.
    pub fn map(&self, name: &str) -> Option<&str> {
        let key = name.trim().to_ascii_lowercase();
        self.maps.iter().find(|(n, _)| *n == key).map(|(_, s)| s.as_str())
    }

    pub fn manifest(&self) -> Vec<ContentInfo> {
        self.content.iter().map(|c| c.info.clone()).collect()
    }

    /// One download chunk of content file `index`.
    pub fn chunk(&self, index: u16, chunk: u32) -> Option<&[u8]> {
        let file = self.content.get(index as usize)?;
        let start = chunk as usize * CHUNK;
        (start < file.data.len()).then(|| &file.data[start..(start + CHUNK).min(file.data.len())])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_example_mod() {
        let set = ModSet::load("mods", &["example".into()]).unwrap();
        assert_eq!(set.loaded.len(), 1);
        assert!(set.map("pit").is_some(), "example map");
        assert!(!set.weapons.is_empty() && !set.script_dirs.is_empty());
        assert!(set.content.iter().any(|c| c.info.name.starts_with("textures/")));
        assert!(set.content.iter().any(|c| c.info.name.starts_with("sounds/")));
        assert!(set.content.iter().any(|c| c.info.name.starts_with("models/")));
        // Chunks cover the file exactly.
        let f = &set.content[0];
        let n = f.data.len().div_ceil(CHUNK) as u32;
        let joined: Vec<u8> = (0..n).flat_map(|i| set.chunk(0, i).unwrap().to_vec()).collect();
        assert_eq!(joined, *f.data);
        assert!(set.chunk(0, n).is_none());
    }

    #[test]
    fn rejects_missing_mods_and_bad_names() {
        assert!(ModSet::load("mods", &["no-such-mod".into()]).is_err());
        assert!(!valid_name("../evil.png") && !valid_name(".hidden") && valid_name("q_stone.png"));
    }
}
