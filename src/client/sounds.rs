//! All game sounds are synthesized at startup: no audio files needed.

use rust_engine::audio::Sound;

const RATE: u32 = 44100;

struct Noise(u32);
impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

fn synth(duration: f32, seed: u32, mut f: impl FnMut(f32, f32) -> f32) -> Sound {
    let n = (duration * RATE as f32) as usize;
    let mut noise = Noise(seed);
    let mut out: Vec<f32> = (0..n).map(|i| f(i as f32 / RATE as f32, noise.next())).collect();
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-6);
    for s in &mut out {
        *s *= 0.9 / peak;
    }
    // Short fade-out to avoid clicks.
    let fade = (RATE as f32 * 0.005) as usize;
    let len = out.len();
    for i in 0..fade.min(len) {
        out[len - 1 - i] *= i as f32 / fade as f32;
    }
    Sound::from_samples(RATE, out)
}

fn sine(t: f32, hz: f32) -> f32 {
    (t * hz * std::f32::consts::TAU).sin()
}

/// One-pole low-pass filter.
struct Lp(f32);
impl Lp {
    fn run(&mut self, x: f32, a: f32) -> f32 {
        self.0 += a * (x - self.0);
        self.0
    }
}

fn gunshot(duration: f32, body_lp: f32, decay: f32, thump_hz: f32, crack: f32, seed: u32) -> Sound {
    let mut lp = Lp(0.0);
    let mut lp2 = Lp(0.0);
    synth(duration, seed, move |t, n| {
        let body = lp.run(n, body_lp) * (-t * decay).exp() * 1.4;
        let tail = lp2.run(n, body_lp * 0.3) * (-t * decay * 0.35).exp() * 0.6;
        let thump = sine(t, thump_hz * (1.0 - t * 2.0).max(0.4)) * (-t * 28.0).exp() * 0.9;
        let snap = n * (-t * 160.0).exp() * crack;
        body + tail + thump + snap
    })
}

pub struct Sounds {
    pub rifle: Sound,
    pub pistol: Sound,
    pub sniper: Sound,
    pub knife: Sound,
    pub step: Sound,
    pub land: Sound,
    pub hit: Sound,
    pub headshot: Sound,
    pub kill: Sound,
    pub dry: Sound,
    pub reload: Sound,
    pub scope: Sound,
    pub hurt: Sound,
    pub rocket: Sound,
    pub explosion: Sound,
    pub grenade: Sound,
    pub shock: Sound,
    pub shock_ball: Sound,
    pub lightning: Sound,
    pub transloc: Sound,
    pub teleport: Sound,
    pub pickup: Sound,
}

impl Sounds {
    pub fn new() -> Self {
        let mut lp = Lp(0.0);
        let mut lp_land = Lp(0.0);
        let mut bp = (Lp(0.0), Lp(0.0));
        Self {
            rifle: gunshot(0.45, 0.35, 16.0, 95.0, 0.7, 11),
            pistol: gunshot(0.4, 0.45, 18.0, 130.0, 0.9, 23),
            sniper: gunshot(1.1, 0.22, 7.0, 55.0, 1.2, 37),
            knife: synth(0.2, 41, move |t, n| {
                let hi = bp.0.run(n, 0.5);
                let band = hi - bp.1.run(hi, 0.05);
                band * (t / 0.2 * std::f32::consts::PI).sin().powi(2)
            }),
            step: synth(0.09, 53, move |t, n| lp.run(n, 0.12) * (-t * 55.0).exp() + sine(t, 70.0) * (-t * 60.0).exp() * 0.3),
            land: synth(0.2, 67, move |t, n| lp_land.run(n, 0.06) * (-t * 25.0).exp() + sine(t, 55.0) * (-t * 30.0).exp() * 0.8),
            hit: synth(0.07, 71, |t, _| sine(t, 1400.0) * (-t * 55.0).exp()),
            headshot: synth(0.45, 79, |t, _| {
                (sine(t, 2350.0) + 0.6 * sine(t, 3720.0) + 0.3 * sine(t, 5100.0)) * (-t * 11.0).exp()
            }),
            kill: synth(0.25, 83, |t, _| {
                let a = sine(t, 880.0) * (-t * 30.0).exp();
                let b = if t > 0.08 { sine(t, 1320.0) * (-(t - 0.08) * 18.0).exp() } else { 0.0 };
                a + b
            }),
            dry: synth(0.03, 89, |t, n| n * (-t * 300.0).exp() + sine(t, 3000.0) * (-t * 200.0).exp()),
            reload: synth(0.5, 97, |t, n| {
                let click = |t0: f32| if t >= t0 { (n * 0.7 + sine(t, 2200.0)) * (-(t - t0) * 120.0).exp() } else { 0.0 };
                click(0.0) + click(0.32) * 1.2
            }),
            scope: synth(0.05, 101, |t, n| n * (-t * 150.0).exp() * 0.5 + sine(t, 1800.0) * (-t * 90.0).exp()),
            hurt: synth(0.18, 103, |t, n| (sine(t, 160.0) + n * 0.3) * (-t * 18.0).exp()),
            rocket: {
                let mut lp = Lp(0.0);
                synth(0.6, 107, move |t, n| {
                    let whoosh = lp.run(n, 0.08 + t * 0.2) * (t / 0.05).min(1.0) * (-t * 4.0).exp() * 1.5;
                    whoosh + sine(t, 70.0) * (-t * 20.0).exp() * 0.7
                })
            },
            explosion: {
                let mut lp = Lp(0.0);
                let mut lp2 = Lp(0.0);
                synth(1.4, 109, move |t, n| {
                    let rumble = lp.run(n, 0.04) * (-t * 3.0).exp() * 3.0;
                    let crack = lp2.run(n, 0.4) * (-t * 14.0).exp();
                    rumble + crack + sine(t, 42.0 * (1.0 - t * 0.3)) * (-t * 4.0).exp() * 0.9
                })
            },
            grenade: synth(0.2, 113, |t, n| sine(t, 110.0) * (-t * 22.0).exp() + n * (-t * 90.0).exp() * 0.6),
            shock: synth(0.35, 127, |t, n| {
                let f = 1400.0 * (-t * 8.0).exp() + 180.0;
                (sine(t, f) * 0.8 + n * 0.25) * (-t * 9.0).exp()
            }),
            shock_ball: synth(0.45, 131, |t, _| sine(t, 260.0 + (t * 40.0).sin() * 60.0) * (1.0 - t / 0.45)),
            lightning: synth(0.07, 137, |t, n| {
                let saw = ((t * 110.0).fract() * 2.0 - 1.0) * 0.7;
                (saw + n * 0.5) * (1.0 - t / 0.07)
            }),
            transloc: synth(0.16, 139, |t, _| sine(t, 1200.0 + t * 3000.0) * (-t * 14.0).exp()),
            pickup: synth(0.3, 151, |t, _| {
                let a = sine(t, 660.0) * (-t * 12.0).exp();
                let b = if t > 0.07 { sine(t, 990.0) * (-(t - 0.07) * 10.0).exp() } else { 0.0 };
                a + b
            }),
            teleport: synth(0.45, 149, |t, n| {
                (sine(t, 400.0 + t * 2400.0) * 0.7 + sine(t, 800.0 + t * 3600.0) * 0.4 + n * 0.1) * (1.0 - t / 0.45)
            }),
        }
    }
}
