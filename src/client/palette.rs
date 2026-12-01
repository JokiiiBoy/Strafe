//! A 256-color palette in the spirit of mid-90s shooters: 16 ramps of 16
//! shades, heavy on browns, rust, olive and grays, with a few saturated
//! ramps for lava, blood and team colors. Every frame is snapped to it.

/// Brightest color of each ramp (sRGB 0..1). Ramps fade toward black.
const RAMPS: [[f32; 3]; 16] = [
    [0.92, 0.92, 0.92], // gray
    [0.78, 0.62, 0.44], // tan
    [0.62, 0.46, 0.30], // brown
    [0.48, 0.34, 0.22], // dark brown
    [0.60, 0.58, 0.40], // olive
    [0.45, 0.52, 0.36], // moss
    [0.80, 0.48, 0.26], // rust
    [0.88, 0.28, 0.20], // red
    [0.65, 0.18, 0.14], // blood
    [1.00, 0.78, 0.32], // gold
    [1.00, 0.56, 0.16], // lava orange
    [0.86, 0.66, 0.54], // skin
    [0.46, 0.50, 0.62], // steel blue
    [0.32, 0.50, 0.86], // blue
    [0.82, 0.56, 1.00], // purple (shock rifle)
    [0.66, 0.67, 0.70], // cool gray
];

pub fn palette() -> Vec<[u8; 3]> {
    let mut out = Vec::with_capacity(256);
    for (r, base) in RAMPS.iter().enumerate() {
        for i in 0..16 {
            // Non-linear ramp: more dark shades, like a classic colormap.
            let t = ((i + 1) as f32 / 16.0).powf(1.25);
            // Shadows drift slightly warmer for the gritty look.
            let warm = (1.0 - t) * 0.06;
            let c = [base[0] * t + warm * 0.5, base[1] * t + warm * 0.2, base[2] * t];
            let c = if r == 0 && i == 0 { [0.0; 3] } else { c };
            out.push(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn has_256_colors_including_black() {
        let p = super::palette();
        assert_eq!(p.len(), 256);
        assert!(p.contains(&[0, 0, 0]));
    }
}
