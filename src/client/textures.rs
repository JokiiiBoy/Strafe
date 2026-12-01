//! Procedural pixel-art textures (64x64, tileable) for the old-school look.
//! Generated at startup: no image files needed.

pub const SIZE: usize = 64;

/// Names usable with the map `tex` command.
pub const NAMES: [&str; 13] = [
    "dustfloor", "concrete", "brick", "sandstone", "plaster", "crate", "metal", "wood", "hazard", "tech", "darkmetal",
    "grime", "gunmetal",
];

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8DA6_B343) ^ (y as u32).wrapping_mul(0xD816_3841) ^ seed.wrapping_mul(0xCB1A_B31F);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5BD1_E995);
    h ^= h >> 15;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Tileable value noise with `cells` cells across the texture.
fn noise(x: usize, y: usize, cells: usize, seed: u32) -> f32 {
    let f = cells as f32 / SIZE as f32;
    let (fx, fy) = (x as f32 * f, y as f32 * f);
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let c = cells as i32;
    let h = |i: i32, j: i32| hash(i.rem_euclid(c), j.rem_euclid(c), seed);
    let a = h(x0, y0) + (h(x0 + 1, y0) - h(x0, y0)) * sx;
    let b = h(x0, y0 + 1) + (h(x0 + 1, y0 + 1) - h(x0, y0 + 1)) * sx;
    a + (b - a) * sy
}

/// Multi-octave noise in 0..1.
fn fbm(x: usize, y: usize, seed: u32) -> f32 {
    (noise(x, y, 4, seed) * 0.5 + noise(x, y, 8, seed + 1) * 0.3 + noise(x, y, 16, seed + 2) * 0.2).clamp(0.0, 1.0)
}

type Rgb = [f32; 3];

fn mul(c: Rgb, k: f32) -> Rgb {
    [c[0] * k, c[1] * k, c[2] * k]
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn generate(f: impl Fn(usize, usize) -> Rgb) -> Vec<u8> {
    let mut out = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let c = f(x, y);
            // 5 bits per channel, like 16-bit era textures.
            for v in c {
                let q = ((v.clamp(0.0, 1.0) * 31.0).round() / 31.0 * 255.0) as u8;
                out.push(q);
            }
            out.push(255);
        }
    }
    out
}

/// Darken pixels near the edge of a rectangular cell (bevel / seam).
fn seam(local: usize, size: usize) -> f32 {
    if local == 0 {
        0.6
    } else if local == size - 1 {
        0.8
    } else if local == 1 {
        1.08
    } else {
        1.0
    }
}

pub fn texture(name: &str) -> Vec<u8> {
    match name {
        "dustfloor" => generate(|x, y| {
            let tile = 32;
            let base = [0.70, 0.62, 0.47];
            let t = hash((x / tile) as i32, (y / tile) as i32, 3) * 0.12 + 0.94;
            let n = fbm(x, y, 11) * 0.25 + 0.85;
            let speck = if hash(x as i32, y as i32, 5) > 0.97 { 0.75 } else { 1.0 };
            mul(base, t * n * speck * seam(x % tile, tile) * seam(y % tile, tile))
        }),
        "concrete" => generate(|x, y| {
            let n = fbm(x, y, 21) * 0.3 + 0.78;
            let pit = if hash(x as i32, y as i32, 22) > 0.96 { 0.7 } else { 1.0 };
            let line = if y % 32 == 0 { 0.7 } else { 1.0 };
            mul([0.58, 0.58, 0.56], n * pit * line)
        }),
        "brick" => generate(|x, y| {
            let (bw, bh) = (16, 8);
            let row = y / bh;
            let off = if row % 2 == 0 { 0 } else { bw / 2 };
            let bx = (x + off) % SIZE;
            let (lx, ly) = (bx % bw, y % bh);
            if lx == 0 || ly == 0 {
                return mul([0.62, 0.58, 0.5], fbm(x, y, 31) * 0.2 + 0.8);
            }
            let id = hash((bx / bw) as i32, row as i32, 32);
            let base = mix([0.55, 0.28, 0.2], [0.68, 0.42, 0.3], id);
            let n = fbm(x, y, 33) * 0.3 + 0.8;
            mul(base, n * if ly == 1 { 1.1 } else if ly == bh - 1 { 0.85 } else { 1.0 })
        }),
        "sandstone" => generate(|x, y| {
            let (bw, bh) = (32, 16);
            let row = y / bh;
            let off = if row % 2 == 0 { 0 } else { bw / 2 };
            let bx = (x + off) % SIZE;
            let id = hash((bx / bw) as i32, row as i32, 41);
            let base = mix([0.72, 0.62, 0.44], [0.82, 0.72, 0.52], id);
            let n = fbm(x, y, 42) * 0.28 + 0.82;
            let erosion = if noise(x, y, 16, 43) > 0.78 { 0.82 } else { 1.0 };
            mul(base, n * erosion * seam(bx % bw, bw) * seam(y % bh, bh))
        }),
        "plaster" => generate(|x, y| {
            let n = fbm(x, y, 51) * 0.18 + 0.86;
            let stain = noise(x, y, 4, 52);
            let base = mix([0.78, 0.74, 0.64], [0.62, 0.58, 0.48], (stain - 0.55).max(0.0) * 2.0);
            let crack = if (noise(x, y, 32, 53) - 0.5).abs() < 0.015 { 0.7 } else { 1.0 };
            mul(base, n * crack)
        }),
        "crate" => generate(|x, y| {
            let wood = [0.62, 0.44, 0.24];
            let grain = noise(x, y / 6, 32, 61) * 0.25 + noise(x / 2, y, 8, 62) * 0.1 + 0.75;
            let frame = 6;
            let edge = x < frame || y < frame || x >= SIZE - frame || y >= SIZE - frame;
            let d1 = (x as i32 - y as i32).abs();
            let d2 = (x as i32 + y as i32 - (SIZE as i32 - 1)).abs();
            let brace = d1 < 5 || d2 < 5;
            let nail = (x == 3 || x == SIZE - 4) && (y == 3 || y == SIZE - 4);
            if nail {
                return [0.25, 0.25, 0.27];
            }
            if edge {
                let k = if x == 0 || y == 0 { 0.6 } else if x == frame - 1 || y == frame - 1 { 0.7 } else { 0.85 };
                return mul(wood, grain * k);
            }
            if brace {
                let k = if d1 == 4 || d2 == 4 { 0.7 } else { 0.95 };
                return mul(wood, grain * k);
            }
            let plank = if (y - frame) % 13 == 0 { 0.65 } else { 1.0 };
            mul(mul(wood, 0.85), grain * plank)
        }),
        "metal" => generate(|x, y| {
            let base = [0.5, 0.52, 0.55];
            // Diamond plate: raised diagonal ribs on an 8 px grid.
            let (cx, cy) = (x % 8, y % 8);
            let rib = if (y / 8) % 2 == 0 { cx as i32 - cy as i32 } else { cx as i32 + cy as i32 - 7 };
            let raised = rib.abs() <= 1 && (2..6).contains(&cx);
            let n = fbm(x, y, 71) * 0.2 + 0.85;
            let rust = noise(x, y, 8, 72);
            let col = mix(base, [0.5, 0.33, 0.2], ((rust - 0.7) * 3.0).clamp(0.0, 0.8));
            let rivet = (x % 32 == 3 || x % 32 == 28) && (y % 32 == 3 || y % 32 == 28);
            let k = if rivet { 1.3 } else if raised { 1.18 } else { 1.0 };
            mul(col, n * k * seam(x % 32, 32) * seam(y % 32, 32))
        }),
        "wood" => generate(|x, y| {
            let pw = 16;
            let id = hash((x / pw) as i32, 0, 81);
            let base = mix([0.55, 0.38, 0.2], [0.68, 0.5, 0.3], id);
            let grain = noise(x / 3 + (x / pw) * 7, y, 16, 82) * 0.3 + 0.75;
            let knot = if noise(x, y, 8, 83) > 0.82 { 0.8 } else { 1.0 };
            mul(base, grain * knot * seam(x % pw, pw))
        }),
        "hazard" => generate(|x, y| {
            let stripe = ((x + y) / 8) % 2 == 0;
            let base = if stripe { [0.85, 0.68, 0.12] } else { [0.12, 0.11, 0.1] };
            let wear = fbm(x, y, 91);
            let worn = mix(base, [0.45, 0.43, 0.4], ((wear - 0.62) * 2.5).clamp(0.0, 1.0));
            mul(worn, fbm(x, y, 92) * 0.2 + 0.85)
        }),
        "tech" => generate(|x, y| {
            let base = [0.42, 0.3, 0.58];
            let n = fbm(x, y, 101) * 0.18 + 0.86;
            let light = (x % 32 == 16) && (y % 32 > 8 && y % 32 < 24);
            if light {
                return [0.7, 0.85, 1.0];
            }
            let groove = if x % 32 == 0 || y % 16 == 0 { 0.6 } else { 1.0 };
            mul(base, n * groove)
        }),
        "darkmetal" => generate(|x, y| {
            let n = fbm(x, y, 111) * 0.25 + 0.8;
            let bolt = x % 16 == 8 && y % 32 == 8;
            mul([0.3, 0.31, 0.33], n * if bolt { 1.6 } else { 1.0 } * seam(y % 32, 32))
        }),
        // Detail layers multiplied with model vertex colors.
        "grime" => generate(|x, y| {
            let n = fbm(x, y, 121) * 0.2 + 0.8;
            let dirt = noise(x, y, 8, 122);
            let k = n * (1.0 - ((dirt - 0.6) * 0.8).clamp(0.0, 0.25));
            let weave = if (x + y) % 2 == 0 { 1.0 } else { 0.95 };
            mul([1.0, 1.0, 1.0], k * weave)
        }),
        "gunmetal" => generate(|x, y| {
            let n = fbm(x, y, 131) * 0.15 + 0.85;
            let scratch = if (noise(x * 4, y, 16, 132) - 0.5).abs() < 0.01 { 1.25 } else { 1.0 };
            mul([1.0, 1.0, 1.0], n * scratch)
        }),
        _ => generate(|x, y| if (x / 8 + y / 8) % 2 == 0 { [1.0, 0.0, 1.0] } else { [0.0, 0.0, 0.0] }), // missing texture
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_generate_and_tile() {
        for name in NAMES {
            let t = texture(name);
            assert_eq!(t.len(), SIZE * SIZE * 4);
            // Not a flat color.
            let first = &t[0..3];
            assert!(t.chunks(4).any(|p| &p[0..3] != first), "{name} is flat");
        }
        // Noise wraps around, so textures tile seamlessly.
        assert!((noise(0, 10, 8, 1) - noise(SIZE, 10, 8, 1)).abs() < 1e-5);
    }

    /// `STRAFE_DUMP_TEXTURES=sheet.png cargo test dump` writes all textures,
    /// each tiled 2x2, into one image.
    #[test]
    fn dump_texture_sheet() {
        let Ok(path) = std::env::var("STRAFE_DUMP_TEXTURES") else { return };
        let cell = SIZE as u32 * 2;
        let cols = 5;
        let rows = (NAMES.len() as u32).div_ceil(cols);
        let mut sheet = image::RgbaImage::new(cell * cols, cell * rows);
        for (i, name) in NAMES.iter().enumerate() {
            let t = texture(name);
            let (ox, oy) = ((i as u32 % cols) * cell, (i as u32 / cols) * cell);
            for y in 0..cell {
                for x in 0..cell {
                    let j = (((y % SIZE as u32) * SIZE as u32 + x % SIZE as u32) * 4) as usize;
                    sheet.put_pixel(ox + x, oy + y, image::Rgba([t[j], t[j + 1], t[j + 2], 255]));
                }
            }
        }
        sheet.save(path).unwrap();
    }
}
