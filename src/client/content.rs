//! Mod content on the client: downloading it from the server (with a local
//! cache), and decoding textures (PNG), sounds (WAV) and models (OBJ).

use crate::shared::protocol::{ClientMsg, ContentInfo};
use rust_engine::audio::Sound;
use rust_engine::mesh::Mesh;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Same as the server's chunk size.
const CHUNK: usize = 1024;
/// Chunk requests in flight at once.
const WINDOW: usize = 48;
const RESEND: Duration = Duration::from_millis(400);

/// FNV-1a, matching the server.
pub fn content_hash(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("strafe").join("content"))
}

fn cache_path(info: &ContentInfo) -> Option<PathBuf> {
    cache_dir().map(|d| d.join(format!("{:016x}", info.hash)))
}

struct FileDownload {
    info: ContentInfo,
    data: Vec<u8>,
    have: Vec<bool>,
    received: usize,
}

/// Downloads every file in a server's content list.
pub struct Downloader {
    files: Vec<FileDownload>,
    /// (file, chunk) -> when it was requested.
    in_flight: HashMap<(u16, u32), Instant>,
    pub total: usize,
}

impl Downloader {
    /// Start downloading what isn't cached yet.
    pub fn new(manifest: Vec<ContentInfo>) -> Self {
        let mut total = 0;
        let files = manifest
            .into_iter()
            .map(|info| {
                let size = info.size as usize;
                total += size;
                let chunks = size.div_ceil(CHUNK).max(1);
                let cached = cache_path(&info).and_then(|p| std::fs::read(p).ok()).filter(|d| d.len() == size && content_hash(d) == info.hash);
                match cached {
                    Some(data) => FileDownload { info, data, have: vec![true; chunks], received: size },
                    None => FileDownload { info, data: vec![0; size], have: vec![size == 0; chunks], received: 0 },
                }
            })
            .collect();
        Self { files, in_flight: HashMap::new(), total }
    }

    pub fn received(&self) -> usize {
        self.files.iter().map(|f| f.received).sum()
    }

    pub fn done(&self) -> bool {
        self.files.iter().all(|f| f.have.iter().all(|h| *h))
    }

    /// Chunk requests to send now (new ones, and re-sends of lost ones).
    pub fn requests(&mut self) -> Vec<ClientMsg> {
        let now = Instant::now();
        self.in_flight.retain(|_, t| now.duration_since(*t) < RESEND);
        let mut out = Vec::new();
        'files: for (i, f) in self.files.iter().enumerate() {
            for (c, have) in f.have.iter().enumerate() {
                if self.in_flight.len() >= WINDOW {
                    break 'files;
                }
                let key = (i as u16, c as u32);
                if !*have && !self.in_flight.contains_key(&key) {
                    self.in_flight.insert(key, now);
                    out.push(ClientMsg::Download { index: key.0, chunk: key.1 });
                }
            }
        }
        out
    }

    pub fn on_chunk(&mut self, index: u16, chunk: u32, data: &[u8]) {
        self.in_flight.remove(&(index, chunk));
        let Some(f) = self.files.get_mut(index as usize) else { return };
        let start = chunk as usize * CHUNK;
        let c = chunk as usize;
        if c >= f.have.len() || f.have[c] || start + data.len() > f.data.len() || (data.len() != CHUNK && start + data.len() != f.data.len()) {
            return;
        }
        f.data[start..start + data.len()].copy_from_slice(data);
        f.have[c] = true;
        f.received += data.len();
    }

    /// All files, checked against their hashes and saved to the cache.
    pub fn finish(self) -> anyhow::Result<ModContent> {
        let mut files = HashMap::new();
        for f in self.files {
            anyhow::ensure!(content_hash(&f.data) == f.info.hash, "{} is corrupt", f.info.name);
            if let Some(path) = cache_path(&f.info) {
                if !path.exists() {
                    let _ = std::fs::create_dir_all(path.parent().unwrap());
                    let _ = std::fs::write(&path, &f.data);
                }
            }
            files.insert(f.info.name, f.data);
        }
        Ok(ModContent { files })
    }
}

/// Downloaded mod content, by path (`textures/x.png`, `sounds/y.wav`, `models/z.obj`).
#[derive(Default)]
pub struct ModContent {
    pub files: HashMap<String, Vec<u8>>,
}

impl ModContent {
    /// (texture name, RGBA pixels, width, height) for every PNG.
    pub fn textures(&self) -> Vec<(String, Vec<u8>, u32, u32)> {
        let mut out = Vec::new();
        for (name, data) in &self.files {
            let Some(stem) = name.strip_prefix("textures/").and_then(|n| n.strip_suffix(".png")) else { continue };
            match image::load_from_memory_with_format(data, image::ImageFormat::Png) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    if w <= 1024 && h <= 1024 {
                        out.push((stem.to_string(), rgba.into_raw(), w, h));
                    }
                }
                Err(e) => log::warn!("mod texture {name}: {e}"),
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// (sound name, sound) for every WAV.
    pub fn sounds(&self) -> Vec<(String, Sound)> {
        let mut out = Vec::new();
        for (name, data) in &self.files {
            let Some(stem) = name.strip_prefix("sounds/").and_then(|n| n.strip_suffix(".wav")) else { continue };
            match decode_wav(data) {
                Ok(s) => out.push((stem.to_string(), s)),
                Err(e) => log::warn!("mod sound {name}: {e}"),
            }
        }
        out
    }

    pub fn sound(&self, path: &str) -> Option<Sound> {
        decode_wav(self.files.get(path)?).map_err(|e| log::warn!("mod sound {path}: {e}")).ok()
    }

    /// A model by path (`models/x.obj`), with colors from `models/x.mtl` if present.
    pub fn model(&self, path: &str) -> Option<Mesh> {
        let obj = std::str::from_utf8(self.files.get(path)?).ok()?;
        let mtl = path.strip_suffix(".obj").and_then(|stem| self.files.get(&format!("{stem}.mtl"))).and_then(|m| std::str::from_utf8(m).ok());
        Mesh::parse_obj(obj, mtl).map_err(|e| log::warn!("mod model {path}: {e}")).ok()
    }
}

/// Decode a WAV file (PCM 8/16/24/32-bit or float) to mono.
pub fn decode_wav(data: &[u8]) -> anyhow::Result<Sound> {
    anyhow::ensure!(data.len() > 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE", "not a WAV file");
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    let mut pos = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32_at(pos + 4) as usize;
        let body = pos + 8;
        anyhow::ensure!(body + size <= data.len() || id == b"data", "truncated WAV");
        if id == b"fmt " {
            anyhow::ensure!(size >= 16, "bad fmt chunk");
            fmt = Some((u16_at(body), u16_at(body + 2), u32_at(body + 4), u16_at(body + 14)));
        } else if id == b"data" {
            let (format, channels, rate, bits) = fmt.ok_or_else(|| anyhow::anyhow!("data before fmt"))?;
            anyhow::ensure!((1..=8).contains(&channels) && (4000..=192_000).contains(&rate), "unsupported channels/rate");
            let end = (body + size).min(data.len());
            let bytes = (bits / 8) as usize;
            anyhow::ensure!((1..=4).contains(&bytes), "unsupported bit depth");
            let frame = bytes * channels as usize;
            let mut samples = Vec::with_capacity((end - body) / frame);
            let mut i = body;
            while i + frame <= end {
                let mut sum = 0.0f32;
                for c in 0..channels as usize {
                    let j = i + c * bytes;
                    sum += match (format, bits) {
                        (1, 8) => (data[j] as f32 - 128.0) / 128.0,
                        (1, 16) => i16::from_le_bytes([data[j], data[j + 1]]) as f32 / 32768.0,
                        (1, 24) => (i32::from_le_bytes([0, data[j], data[j + 1], data[j + 2]]) >> 8) as f32 / 8_388_608.0,
                        (1, 32) => i32::from_le_bytes([data[j], data[j + 1], data[j + 2], data[j + 3]]) as f32 / 2_147_483_648.0,
                        (3, 32) => f32::from_le_bytes([data[j], data[j + 1], data[j + 2], data[j + 3]]),
                        _ => anyhow::bail!("unsupported WAV format {format} / {bits} bits"),
                    };
                }
                samples.push((sum / channels as f32).clamp(-1.0, 1.0));
                i += frame;
            }
            // At most 60 s per sound.
            samples.truncate(rate as usize * 60);
            return Ok(Sound::from_samples(rate, samples));
        }
        pos = body + size + (size & 1);
    }
    anyhow::bail!("WAV has no data")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav16(samples: &[i16], channels: u16) -> Vec<u8> {
        let mut b = Vec::new();
        let data_len = (samples.len() * 2) as u32;
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&22050u32.to_le_bytes());
        b.extend_from_slice(&(22050u32 * 2 * channels as u32).to_le_bytes());
        b.extend_from_slice(&(2 * channels).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            b.extend_from_slice(&s.to_le_bytes());
        }
        b
    }

    #[test]
    fn wav_decodes_and_mixes_to_mono() {
        let s = decode_wav(&wav16(&[16384, -16384, 32767, 32767], 2)).unwrap();
        assert_eq!(s.samples().len(), 2);
        assert!(s.samples()[0].abs() < 1e-4 && s.samples()[1] > 0.99);
        assert!(decode_wav(b"RIFF....WAVEjunk").is_err());
        assert!(decode_wav(&[0u8; 4]).is_err());
    }

    #[test]
    fn download_reassembles_files() {
        let data: Vec<u8> = (0..2500u32).map(|i| (i * 7) as u8).collect();
        let info = ContentInfo { name: "sounds/test.wav".into(), size: data.len() as u32, hash: content_hash(&data) };
        let mut d = Downloader::new(vec![info.clone()]);
        // Pretend nothing is cached for this test file.
        d.files[0].have = vec![false; 3];
        d.files[0].received = 0;
        let reqs = d.requests();
        assert_eq!(reqs.len(), 3);
        for c in [2u32, 0, 1] {
            let start = c as usize * CHUNK;
            d.on_chunk(0, c, &data[start..(start + CHUNK).min(data.len())]);
        }
        // A bogus chunk is ignored.
        d.on_chunk(0, 9, &[1, 2, 3]);
        assert!(d.done() && d.received() == data.len());
        let content = d.finish().unwrap();
        assert_eq!(content.files["sounds/test.wav"], data);
    }
}
