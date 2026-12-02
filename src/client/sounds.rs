//! All game sounds are synthesized at startup: no audio files needed.
//!
//! A tiny modular synth: noise sources, resonant state-variable filters,
//! FM operators, saturation and a Schroeder room reverb. Most weapons get a
//! few variations (different noise and slight pitch shifts) so rapid fire
//! doesn't sound like a machine-gunned sample.

use crate::shared::weapons::WeaponKind;
use rust_engine::audio::Sound;
use std::cell::Cell;
use std::f32::consts::{PI, TAU};

const RATE: f32 = 44100.0;

// ------------------------------------------------------------------ building blocks

struct Noise(u32);
impl Noise {
    fn white(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Brown-ish noise (integrated white noise): rumbles.
struct Brown(f32);
impl Brown {
    fn run(&mut self, white: f32) -> f32 {
        self.0 = (self.0 + white * 0.06) * 0.985;
        self.0 * 4.0
    }
}

/// Resonant state-variable filter (Chamberlin). Cutoff in Hz, q ≥ 0.5.
#[derive(Default)]
struct Svf {
    low: f32,
    band: f32,
}

struct SvfOut {
    low: f32,
    band: f32,
    high: f32,
}

impl Svf {
    fn run(&mut self, x: f32, cutoff: f32, q: f32) -> SvfOut {
        let f = 2.0 * (PI * cutoff.clamp(20.0, RATE * 0.2) / RATE).sin();
        let damp = 1.0 / q.max(0.5);
        self.low += f * self.band;
        let high = x - self.low - damp * self.band;
        self.band += f * high;
        SvfOut { low: self.low, band: self.band, high }
    }
}

/// Phase-accumulating oscillator, so pitch sweeps stay smooth.
#[derive(Default)]
struct Osc(f32);
impl Osc {
    fn sine(&mut self, hz: f32) -> f32 {
        self.0 = (self.0 + hz / RATE).fract();
        (self.0 * TAU).sin()
    }
    fn saw(&mut self, hz: f32) -> f32 {
        self.0 = (self.0 + hz / RATE).fract();
        self.0 * 2.0 - 1.0
    }
    fn square(&mut self, hz: f32) -> f32 {
        self.0 = (self.0 + hz / RATE).fract();
        if self.0 < 0.5 {
            1.0
        } else {
            -1.0
        }
    }
}

/// Two-operator FM voice.
#[derive(Default)]
struct Fm {
    carrier: f32,
    modulator: f32,
}
impl Fm {
    fn run(&mut self, hz: f32, ratio: f32, index: f32) -> f32 {
        self.modulator = (self.modulator + hz * ratio / RATE).fract();
        let m = (self.modulator * TAU).sin() * index;
        self.carrier = (self.carrier + hz / RATE).fract();
        (self.carrier * TAU + m).sin()
    }
}

fn decay(t: f32, rate: f32) -> f32 {
    (-t * rate).exp()
}

/// Fast attack, exponential decay.
fn ad(t: f32, attack: f32, rate: f32) -> f32 {
    (t / attack).min(1.0) * (-(t - attack).max(0.0) * rate).exp()
}

/// Soft clipping.
fn drive(x: f32, amount: f32) -> f32 {
    (x * amount).tanh()
}

/// Schroeder reverb: 4 parallel combs into 2 series allpasses.
fn reverb(dry: &[f32], room: f32, wet: f32, tail: f32) -> Vec<f32> {
    let extra = (tail * RATE) as usize;
    let n = dry.len() + extra;
    let combs = [1116, 1188, 1277, 1356].map(|d| (d as f32 * room) as usize);
    let allpasses = [556, 441].map(|d| (d as f32 * room) as usize);
    let feedback = 0.78;
    let mut out = vec![0.0f32; n];
    for &d in &combs {
        let mut buf = vec![0.0f32; d.max(1)];
        let mut lp = 0.0;
        for (i, o) in out.iter_mut().enumerate() {
            let x = dry.get(i).copied().unwrap_or(0.0);
            let k = i % buf.len();
            let y = buf[k];
            lp += 0.45 * (y - lp); // damping: highs die first
            buf[k] = x + lp * feedback;
            *o += y * 0.25;
        }
    }
    for &d in &allpasses {
        let mut buf = vec![0.0f32; d.max(1)];
        for (i, o) in out.iter_mut().enumerate() {
            let k = i % buf.len();
            let y = buf[k];
            let v = *o + y * 0.5;
            buf[k] = v;
            *o = y - v * 0.5;
        }
    }
    (0..n).map(|i| dry.get(i).copied().unwrap_or(0.0) + out[i] * wet).collect()
}

/// Render `duration` seconds of `f(t, white_noise)`, then normalize.
fn render(duration: f32, seed: u32, mut f: impl FnMut(f32, f32) -> f32) -> Vec<f32> {
    let n = (duration * RATE) as usize;
    let mut noise = Noise(seed.wrapping_mul(2_654_435_761).max(1));
    (0..n).map(|i| f(i as f32 / RATE, noise.white())).collect()
}

fn finish(mut out: Vec<f32>, gain: f32) -> Sound {
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-6);
    for s in &mut out {
        *s *= gain / peak;
    }
    // Short fades to avoid clicks.
    let fade = (RATE * 0.004) as usize;
    let len = out.len();
    for i in 0..fade.min(len) {
        out[len - 1 - i] *= i as f32 / fade as f32;
    }
    Sound::from_samples(RATE as u32, out)
}

fn synth(duration: f32, seed: u32, f: impl FnMut(f32, f32) -> f32) -> Sound {
    finish(render(duration, seed, f), 0.9)
}

/// Synthesize with room reverb (`room` scales the room size, `wet` the mix).
fn synth_room(duration: f32, seed: u32, room: f32, wet: f32, f: impl FnMut(f32, f32) -> f32) -> Sound {
    let dry = render(duration, seed, f);
    finish(reverb(&dry, room, wet, 0.25 * room), 0.9)
}

/// A few variations of one sound, played round-robin.
pub struct Bank {
    sounds: Vec<Sound>,
    next: Cell<usize>,
}

impl Bank {
    fn single(sound: Sound) -> Self {
        Self { sounds: vec![sound], next: Cell::new(0) }
    }
    fn new(count: u32, mut make: impl FnMut(u32, f32) -> Sound) -> Self {
        // Variation k: its own noise seed and a slight pitch offset.
        let pitch = [1.0, 0.96, 1.04, 0.93, 1.07];
        Self { sounds: (0..count).map(|k| make(k * 7919 + 1, pitch[k as usize % pitch.len()])).collect(), next: Cell::new(0) }
    }
    pub fn get(&self) -> &Sound {
        let i = self.next.get();
        self.next.set((i + 1) % self.sounds.len());
        &self.sounds[i]
    }
}

// ------------------------------------------------------------------ instruments

/// Gunshot: noise crack through a sweeping filter, a sub thump with a pitch
/// drop, saturation, and a room tail.
struct Shot {
    duration: f32,
    /// Filter cutoff at the start and how fast it falls.
    bright: f32,
    sweep: f32,
    /// Body decay rate.
    decay: f32,
    thump_hz: f32,
    thump: f32,
    crack: f32,
    drive: f32,
    room: f32,
    wet: f32,
}

fn gunshot(s: &Shot, seed: u32, pitch: f32) -> Sound {
    let mut f = Svf::default();
    let mut tail = Svf::default();
    let mut sub = Osc::default();
    let mut brown = Brown(0.0);
    synth_room(s.duration, seed, s.room, s.wet, move |t, n| {
        let cutoff = s.bright * pitch * decay(t, s.sweep) + 200.0;
        let body = f.run(n, cutoff, 0.9).low * decay(t, s.decay) * 1.6;
        let rumble = tail.run(brown.run(n), 400.0, 0.7).low * decay(t, s.decay * 0.3) * 0.8;
        let thump = sub.sine(s.thump_hz * pitch * (0.45 + 0.55 * decay(t, 25.0))) * ad(t, 0.002, 22.0) * s.thump;
        let snap = n * decay(t, 220.0) * s.crack;
        drive(body + rumble + thump + snap, s.drive)
    })
}

/// Metallic clank: a cluster of inharmonic partials.
fn clank(t: f32, base: f32, rate: f32) -> f32 {
    [1.0, 2.76, 5.4, 8.93].iter().zip([1.0, 0.6, 0.35, 0.2]).map(|(r, a)| (t * base * r * TAU).sin() * a).sum::<f32>() * decay(t, rate)
}

fn click_at(t: f32, t0: f32, n: f32, base: f32) -> f32 {
    if t < t0 {
        return 0.0;
    }
    let u = t - t0;
    n * decay(u, 300.0) * 0.6 + clank(u, base, 60.0) * 0.5
}

/// Crossfade the last `fade` seconds into the start so the sound loops
/// without a click.
fn make_loop(mut v: Vec<f32>, fade: f32) -> Sound {
    let f = ((fade * RATE) as usize).min(v.len() / 2);
    let len = v.len() - f;
    for i in 0..f {
        let a = i as f32 / f as f32;
        v[i] = v[i] * a + v[len + i] * (1.0 - a);
    }
    v.truncate(len);
    let peak = v.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-6);
    for s in &mut v {
        *s *= 0.9 / peak;
    }
    Sound::from_samples(RATE as u32, v)
}

/// Brassy FM chord stab for a multi-kill; more kills, more notes, higher.
fn stinger(kills: u32) -> Sound {
    let root = 196.0 * 2f32.powf((kills as f32 - 2.0) * 2.0 / 12.0);
    let notes: Vec<f32> = [1.0, 1.26, 1.5, 2.0, 2.52].iter().take(kills as usize + 1).map(|r| root * r).collect();
    let mut voices: Vec<Fm> = notes.iter().map(|_| Fm::default()).collect();
    synth_room(1.1, 300 + kills, 1.2, 0.4, move |t, _| {
        let mut x = 0.0;
        for (k, (hz, v)) in notes.iter().zip(voices.iter_mut()).enumerate() {
            let t0 = k as f32 * 0.06;
            if t >= t0 {
                let u = t - t0;
                x += v.run(*hz, 1.0, 2.5 * decay(u, 4.0) + 0.6) * ad(u, 0.01, 3.2);
            }
        }
        drive(x * 0.6, 1.3)
    })
}

/// A dark, moody loop in D minor (~29 s): drone, pulsing bass, a plucked
/// arpeggio with echo, and soft industrial percussion. The reverb tail is
/// wrapped around so it loops seamlessly.
fn music() -> Sound {
    const BEAT: f32 = 0.6; // 100 bpm
    const BEATS: usize = 48;
    let len = BEAT * BEATS as f32;
    // Chord per 12 beats: Dm, Bb, C, Am (root, third, fifth in Hz).
    let chords: [[f32; 3]; 4] = [[146.8, 174.6, 220.0], [116.5, 146.8, 174.6], [130.8, 164.8, 196.0], [110.0, 130.8, 164.8]];
    let mut drone = (Osc::default(), Osc::default(), Svf::default());
    let mut bass = Osc::default();
    let mut pluck = Fm::default();
    let mut pluck_f = Svf::default();
    let mut perc = Svf::default();
    let mut hat_f = Svf::default();
    let dry = render(len, 401, move |t, n| {
        let beat = t / BEAT;
        let chord = chords[(beat as usize / 12) % 4];
        let in_beat = beat.fract() * BEAT;
        // Drone: two detuned saws through a slowly opening filter.
        let cutoff = 300.0 + 200.0 * (t * TAU / len * 2.0).sin().abs();
        let saw = drone.0.saw(chord[0] * 0.5) + drone.1.saw(chord[0] * 0.5 * 1.004);
        let pad = drone.2.run(saw, cutoff, 1.2).low * 0.35;
        // Bass pulse on every beat.
        let b = bass.sine(chord[0] * 0.25 * (1.0 + 0.5 * decay(in_beat, 30.0))) * decay(in_beat, 6.0) * 0.55;
        // Arpeggio: eighth notes walking the chord.
        let eighth = (beat * 2.0) as usize;
        let note = chord[[0, 1, 2, 1][eighth % 4]] * if eighth % 8 >= 4 { 2.0 } else { 1.0 };
        let in_eighth = (beat * 2.0).fract() * BEAT * 0.5;
        let arp = pluck_f.run(pluck.run(note * 2.0, 2.0, 1.5 * decay(in_eighth, 12.0)), 2400.0, 0.9).low * decay(in_eighth, 7.0) * 0.22;
        // Percussion: heavy hit on beats 1 and 3, a tick on the off-beats.
        let bar_beat = beat as usize % 4;
        let hit = if bar_beat.is_multiple_of(2) { perc.run(n, 900.0, 0.8).low * decay(in_beat, 14.0) * 0.6 } else { 0.0 };
        let hat = hat_f.run(n, 6500.0, 1.5).band;
        let tick = if in_beat > BEAT * 0.5 { hat * decay(in_beat - BEAT * 0.5, 60.0) * 0.05 } else { 0.0 };
        drive(pad + b + arp + hit + tick, 1.2)
    });
    let wet = reverb(&dry, 1.4, 0.45, 2.0);
    let n = dry.len();
    let mut out = wet[..n].to_vec();
    for (i, s) in wet[n..].iter().enumerate() {
        out[i % n] += s;
    }
    finish(out, 0.8)
}

pub struct Sounds {
    pub hammer_charge: Sound,
    pub hammer: Bank,
    pub machinegun: Bank,
    pub shotgun: Bank,
    pub flak: Bank,
    pub flak_shell: Sound,
    pub rocket: Bank,
    pub rocket_fan: Sound,
    pub grenade: Bank,
    pub shock: Bank,
    pub shock_ball: Sound,
    pub lightning: Bank,
    pub railgun: Sound,
    pub transloc: Sound,
    pub transloc_recall: Sound,
    pub teleport: Sound,
    pub explosion: Bank,
    pub combo: Sound,
    pub step: Bank,
    pub land: Sound,
    pub jump: Sound,
    pub hit: Sound,
    pub headshot: Sound,
    pub kill: Sound,
    pub dry: Sound,
    pub reload: Sound,
    pub scope: Sound,
    pub hurt: Bank,
    pub pickup_weapon: Sound,
    pub pickup_health: Sound,
    pub pickup_mega: Sound,
    pub pickup_armor: Sound,
    pub jumppad: Sound,
    /// Looping background track.
    pub music: Sound,
    /// Seamless ambience loops.
    pub wind: Sound,
    pub lava: Sound,
    pub torch: Sound,
    pub heartbeat: Sound,
    /// Multi-kill stingers: double, multi, mega, monster (index = kills - 2).
    pub multi: [Sound; 4],
    /// Killing spree stinger.
    pub spree: Sound,
    pub first_blood: Sound,
    /// Fire sounds from mods, per weapon slot.
    pub custom_fire: std::collections::HashMap<WeaponKind, Sound>,
    /// A mod replaced something (rebuild to go back to vanilla).
    pub modded: bool,
}

impl Sounds {
    pub fn new() -> Self {
        let mg = Shot { duration: 0.32, bright: 6500.0, sweep: 30.0, decay: 30.0, thump_hz: 110.0, thump: 0.9, crack: 0.5, drive: 1.6, room: 0.8, wet: 0.25 };
        let ssg = Shot { duration: 0.9, bright: 5000.0, sweep: 9.0, decay: 9.0, thump_hz: 62.0, thump: 1.5, crack: 0.9, drive: 2.2, room: 1.2, wet: 0.4 };
        Self {
            hammer_charge: synth(1.0, 3, {
                let mut osc = Osc::default();
                let mut osc2 = Osc::default();
                let mut f = Svf::default();
                move |t, n| {
                    // Rising pneumatic whine with a rattling motor underneath.
                    let hz = 70.0 + t * t * 260.0;
                    let motor = f.run(osc.saw(hz) + n * 0.3, 600.0 + t * 1800.0, 3.0).band;
                    let whine = osc2.sine(hz * 4.0) * 0.25 * t;
                    (motor + whine) * (t / 0.05).min(1.0) * 0.8
                }
            }),
            hammer: Bank::new(3, |seed, p| {
                let mut f = Svf::default();
                let mut sub = Osc::default();
                synth_room(0.6, seed, 0.9, 0.3, move |t, n| {
                    // Hiss of air, a heavy thud and a ringing plate.
                    let hiss = f.run(n, 3000.0 * p, 1.0).high * decay(t, 18.0) * 0.7;
                    let thud = sub.sine(80.0 * p * (0.5 + 0.5 * decay(t, 20.0))) * ad(t, 0.002, 14.0) * 1.4;
                    let ring = clank(t, 310.0 * p, 9.0) * 0.35;
                    drive(hiss + thud + ring, 1.8)
                })
            }),
            machinegun: Bank::new(4, |seed, p| {
                let s = &mg;
                let shot = gunshot(s, seed, p);
                // Add the bolt's mechanical tick.
                let mut v = shot.samples().to_vec();
                let mut nz = Noise(seed + 5);
                for (i, x) in v.iter_mut().enumerate().take((RATE * 0.06) as usize) {
                    let t = i as f32 / RATE;
                    *x += click_at(t, 0.035, nz.white(), 1900.0 * p) * 0.25;
                }
                finish(v, 0.9)
            }),
            shotgun: Bank::new(2, |seed, p| {
                let blast = gunshot(&ssg, seed, p);
                // Break-action clack after the boom.
                let mut v = blast.samples().to_vec();
                v.resize((RATE * 1.0) as usize, 0.0);
                let mut nz = Noise(seed + 9);
                for (i, x) in v.iter_mut().enumerate() {
                    let t = i as f32 / RATE;
                    *x += click_at(t, 0.62, nz.white(), 1300.0) * 0.22 + click_at(t, 0.78, nz.white(), 1600.0) * 0.28;
                }
                finish(v, 0.9)
            }),
            flak: Bank::new(3, |seed, p| {
                let mut f = Svf::default();
                let mut sub = Osc::default();
                let mut brown = Brown(0.0);
                synth_room(0.7, seed, 1.0, 0.35, move |t, n| {
                    // Deep "chunk" plus metal shrapnel rattle.
                    let boom = sub.sine(55.0 * p * (0.6 + 0.4 * decay(t, 12.0))) * ad(t, 0.003, 9.0) * 1.3;
                    let blast = f.run(brown.run(n), 900.0 * p, 0.8).low * decay(t, 10.0);
                    let rattle = clank(t, 720.0 * p, 22.0) * 0.4 + clank((t - 0.03).max(0.0), 1150.0 * p, 30.0) * 0.25;
                    drive(boom + blast + rattle + n * decay(t, 120.0) * 0.4, 2.0)
                })
            }),
            flak_shell: {
                let mut sub = Osc::default();
                let mut f = Svf::default();
                synth_room(0.6, 21, 1.0, 0.3, move |t, n| {
                    let thunk = sub.sine(70.0 * (0.6 + 0.4 * decay(t, 10.0))) * ad(t, 0.004, 9.0);
                    let air = f.run(n, 500.0 + 2500.0 * decay(t, 6.0), 1.5).band * decay(t, 5.0) * 0.8;
                    drive(thunk + air, 1.5)
                })
            },
            rocket: Bank::new(2, |seed, p| {
                let mut f = Svf::default();
                let mut sub = Osc::default();
                synth_room(0.9, seed, 1.0, 0.3, move |t, n| {
                    // Ignition pop, then a roaring whoosh that sweeps down.
                    let pop = sub.sine(90.0 * p) * ad(t, 0.002, 30.0);
                    let roar = f.run(n, 2500.0 * p * decay(t, 2.5) + 300.0, 2.0).band * ad(t, 0.04, 3.5) * 2.0;
                    drive(pop + roar, 1.6)
                })
            }),
            rocket_fan: {
                let mut f = Svf::default();
                let mut g = Svf::default();
                let mut sub = Osc::default();
                synth_room(1.1, 37, 1.1, 0.35, move |t, n| {
                    let pop = sub.sine(80.0) * ad(t, 0.002, 18.0) * 1.3;
                    let roar = f.run(n, 2200.0 * decay(t, 2.0) + 300.0, 2.0).band * ad(t, 0.05, 2.5) * 2.0;
                    let roar2 = g.run(n, 3200.0 * decay(t, 2.4) + 400.0, 2.5).band * ad(t, 0.08, 2.8) * 1.4;
                    drive(pop + roar + roar2, 1.8)
                })
            },
            grenade: Bank::new(2, |seed, p| {
                let mut tube = Osc::default();
                let mut f = Svf::default();
                synth_room(0.4, seed, 0.8, 0.25, move |t, n| {
                    // Hollow "bloop" of a grenade tube.
                    let bloop = tube.sine(150.0 * p * (1.0 + 0.6 * decay(t, 25.0))) * ad(t, 0.003, 16.0);
                    let puff = f.run(n, 900.0, 1.2).band * decay(t, 30.0);
                    bloop + puff
                })
            }),
            shock: Bank::new(3, |seed, p| {
                let mut fm = Fm::default();
                let mut f = Svf::default();
                synth_room(0.6, seed, 0.9, 0.35, move |t, n| {
                    // Bright FM zap dropping in pitch, with static.
                    let hz = (1600.0 * decay(t, 9.0) + 160.0) * p;
                    let zap = fm.run(hz, 1.41, 4.0 * decay(t, 6.0) + 0.5) * decay(t, 7.0);
                    let fizz = f.run(n, 6000.0, 1.0).high * decay(t, 18.0) * 0.35;
                    zap + fizz
                })
            }),
            shock_ball: {
                let mut fm = Fm::default();
                synth_room(0.6, 41, 0.9, 0.3, move |t, _| {
                    let hz = 220.0 + (t * 38.0).sin() * 50.0 + t * 120.0;
                    fm.run(hz, 0.5, 2.5) * ad(t, 0.02, 4.0)
                })
            },
            lightning: Bank::new(3, |seed, p| {
                let mut a = Osc::default();
                let mut b = Osc::default();
                let mut f = Svf::default();
                synth(0.08, seed, move |t, n| {
                    // Buzzing detuned saws with crackle.
                    let buzz = a.saw(110.0 * p) + b.saw(116.0 * p) * 0.8;
                    let crackle = if n > 0.93 { n * 2.0 } else { 0.0 };
                    let x = f.run(buzz + crackle, 2400.0, 2.0).low;
                    drive(x, 1.5) * (1.0 - t / 0.08).max(0.0)
                })
            }),
            railgun: {
                let mut f = Svf::default();
                let mut fm = Fm::default();
                let mut ring = Osc::default();
                let mut sub = Osc::default();
                synth_room(1.4, 43, 1.3, 0.5, move |t, n| {
                    // Supersonic crack, an electric FM sweep and a long hum.
                    let crack = f.run(n, 9000.0 * decay(t, 6.0) + 800.0, 1.4).band * ad(t, 0.001, 10.0) * 1.4;
                    let sweep = fm.run(2400.0 * decay(t, 4.0) + 120.0, 2.01, 3.0 * decay(t, 3.0)) * decay(t, 3.5) * 0.6;
                    let hum = ring.sine(880.0) * ad(t, 0.05, 2.2) * 0.12;
                    let thump = sub.sine(70.0 * (0.5 + 0.5 * decay(t, 15.0))) * ad(t, 0.002, 12.0);
                    drive(crack + sweep + hum + thump, 1.4)
                })
            },
            transloc: {
                // Disc launch: a springy "thwip" with a little whoosh.
                let mut osc = Osc::default();
                let mut f = Svf::default();
                synth(0.22, 47, move |t, n| {
                    let thwip = osc.sine(500.0 + 2600.0 * (1.0 - decay(t, 18.0))) * ad(t, 0.003, 16.0);
                    let air = f.run(n, 1800.0 + 3000.0 * t, 1.2).band * ad(t, 0.01, 12.0) * 0.5;
                    thwip + air
                })
            },
            transloc_recall: {
                let mut osc = Osc::default();
                synth(0.14, 49, move |t, _| osc.sine(2200.0 - t * 9000.0) * ad(t, 0.003, 20.0))
            },
            teleport: {
                // Translocation: a fast, punchy warp (sharp attack, short tail).
                let mut a = Fm::default();
                let mut b = Osc::default();
                let mut f = Svf::default();
                synth_room(0.45, 53, 0.9, 0.35, move |t, n| {
                    let warp = a.run(1800.0 * decay(t, 9.0) + 180.0, 1.5, 3.0 * decay(t, 6.0)) * ad(t, 0.002, 8.0);
                    let zap = f.run(n, 5000.0, 1.0).high * decay(t, 40.0) * 0.6;
                    let shimmer = b.sine(2400.0 + t * 3000.0) * ad(t, 0.01, 10.0) * 0.25;
                    drive(warp + zap + shimmer, 1.3)
                })
            },
            explosion: Bank::new(2, |seed, p| {
                let mut f = Svf::default();
                let mut f2 = Svf::default();
                let mut brown = Brown(0.0);
                let mut sub = Osc::default();
                synth_room(1.6, seed, 1.4, 0.45, move |t, n| {
                    // Crack, a falling low-passed roar and a sub drop.
                    let crack = f.run(n, 5000.0, 0.8).low * decay(t, 25.0) * 1.2;
                    let roar = f2.run(brown.run(n), 1600.0 * p * decay(t, 2.2) + 120.0, 1.1).low * ad(t, 0.004, 2.4) * 2.2;
                    let drop = sub.sine(48.0 * p * (0.6 + 0.4 * decay(t, 4.0))) * ad(t, 0.003, 3.0) * 1.2;
                    drive(crack + roar + drop, 2.4)
                })
            }),
            combo: {
                let mut f = Svf::default();
                let mut fm = Fm::default();
                let mut brown = Brown(0.0);
                synth_room(1.6, 59, 1.5, 0.5, move |t, n| {
                    let roar = f.run(brown.run(n), 1200.0 * decay(t, 2.0) + 100.0, 1.2).low * ad(t, 0.004, 2.2) * 2.0;
                    let zap = fm.run(600.0 * decay(t, 3.0) + 80.0, 1.41, 5.0) * ad(t, 0.002, 3.0) * 0.7;
                    drive(roar + zap, 2.0)
                })
            },
            step: Bank::new(4, |seed, p| {
                let mut f = Svf::default();
                let mut sub = Osc::default();
                synth(0.12, seed, move |t, n| {
                    // Boot on stone: a soft thud and a gritty scuff.
                    let scuff = f.run(n, 1400.0 * p, 1.4).band * decay(t, 45.0);
                    let thud = sub.sine(85.0 * p) * decay(t, 50.0) * 0.6;
                    scuff + thud
                })
            }),
            land: {
                let mut f = Svf::default();
                let mut sub = Osc::default();
                synth(0.3, 61, move |t, n| {
                    let thud = sub.sine(60.0 * (0.6 + 0.4 * decay(t, 20.0))) * ad(t, 0.003, 18.0);
                    let grit = f.run(n, 900.0, 1.0).low * decay(t, 25.0) * 0.8;
                    drive(thud + grit, 1.4)
                })
            },
            jump: {
                let mut f = Svf::default();
                synth(0.1, 67, move |t, n| f.run(n, 700.0, 1.2).band * ad(t, 0.01, 30.0))
            },
            hit: {
                let mut osc = Osc::default();
                synth(0.08, 71, move |t, _| osc.square(1500.0) * 0.4 * decay(t, 60.0))
            },
            headshot: synth(0.5, 79, |t, _| {
                // Bell "ding": inharmonic partials with long decay.
                let s = |hz: f32| (t * hz * TAU).sin();
                (s(2300.0) + 0.5 * s(2300.0 * 2.76) + 0.25 * s(2300.0 * 5.4)) * decay(t, 9.0)
            }),
            kill: synth(0.3, 83, |t, _| {
                let s = |hz: f32| (t * hz * TAU).sin();
                let a = s(784.0) * decay(t, 25.0);
                let b = if t > 0.07 { s(1175.0) * decay(t - 0.07, 14.0) } else { 0.0 };
                a + b
            }),
            dry: synth(0.04, 89, |t, n| n * decay(t, 300.0) + clank(t, 2600.0, 120.0) * 0.5),
            reload: synth(0.5, 97, |t, n| click_at(t, 0.0, n, 1800.0) + click_at(t, 0.3, n, 1400.0) * 1.2),
            scope: synth(0.06, 101, |t, n| n * decay(t, 150.0) * 0.4 + (t * 1800.0 * TAU).sin() * decay(t, 90.0)),
            hurt: Bank::new(3, |seed, p| {
                let mut f = Svf::default();
                let mut osc = Osc::default();
                synth(0.22, seed, move |t, n| {
                    // Grunt: a buzzy voice through a vowel-ish formant.
                    let voice = osc.saw(130.0 * p * (1.0 - t * 0.8)) + n * 0.2;
                    f.run(voice, 650.0 * p, 4.0).band * ad(t, 0.01, 14.0)
                })
            }),
            pickup_weapon: synth(0.4, 103, |t, n| {
                // Rack the gun: two metallic clacks.
                click_at(t, 0.0, n, 1500.0) + click_at(t, 0.13, n, 1100.0) * 1.3
            }),
            pickup_health: synth(0.35, 107, |t, _| {
                let s = |hz: f32| (t * hz * TAU).sin();
                let note = |t0: f32, hz: f32| if t >= t0 { s(hz) * decay(t - t0, 12.0) } else { 0.0 };
                note(0.0, 523.0) + note(0.07, 659.0) + note(0.14, 784.0)
            }),
            pickup_mega: {
                let mut fm = Fm::default();
                synth_room(0.9, 109, 1.2, 0.4, move |t, _| {
                    let hz = 262.0 * (1.0 + (t * 4.0).min(1.0));
                    fm.run(hz, 2.0, 1.5) * ad(t, 0.02, 3.5)
                })
            },
            pickup_armor: synth_room(0.6, 113, 0.9, 0.3, |t, n| {
                // Heavy plate clank plus a bright rising two-note chime.
                let s = |hz: f32| (t * hz * TAU).sin();
                let chime = s(587.0) * ad(t, 0.005, 9.0) + if t > 0.08 { s(880.0) * decay(t - 0.08, 8.0) } else { 0.0 };
                clank(t, 420.0, 14.0) * 0.8 + n * decay(t, 90.0) * 0.4 + chime * 0.5
            }),
            jumppad: synth_room(0.6, 117, 0.9, 0.3, {
                let mut osc = Osc::default();
                let mut f = Svf::default();
                move |t, n| {
                    // Springy "thoom": a bass note bending up plus a rush of air.
                    let boing = osc.sine(70.0 + 260.0 * (1.0 - decay(t, 9.0))) * ad(t, 0.003, 7.0);
                    let air = f.run(n, 600.0 + 3000.0 * t, 1.5).band * ad(t, 0.02, 6.0) * 0.6;
                    drive(boing + air, 1.4)
                }
            }),
            music: music(),
            wind: make_loop(render(12.0, 201, {
                let mut f = Svf::default();
                let mut g = Svf::default();
                move |t, n| {
                    // Two bands of noise with slow gusts (whole cycles over the loop).
                    let gust = 0.55 + 0.45 * (t * TAU / 6.0).sin() * (t * TAU / 4.0).cos();
                    let low = f.run(n, 260.0 + 140.0 * gust, 1.2).band;
                    let whistle = g.run(n, 900.0 + 400.0 * (t * TAU / 3.0).sin(), 6.0).band * 0.25;
                    (low + whistle) * gust
                }
            }), 0.5),
            lava: make_loop(render(8.0, 203, {
                let mut f = Svf::default();
                let mut brown = Brown(0.0);
                let mut sub = Osc::default();
                let mut nz = Noise(77);
                let mut next = 0.0f32;
                let mut bubble_t = -1.0f32;
                let mut bubble_hz = 200.0f32;
                move |t, n| {
                    // Deep rumble plus random bubbles popping.
                    let rumble = f.run(brown.run(n), 140.0, 0.8).low * 1.5 + sub.sine(41.0) * 0.25;
                    if t >= next {
                        bubble_t = t;
                        bubble_hz = 140.0 + (nz.white() + 1.0) * 160.0;
                        next = t + 0.08 + (nz.white() + 1.0) * 0.25;
                    }
                    let u = t - bubble_t;
                    let bubble = if u >= 0.0 { (u * bubble_hz * (1.0 + u * 8.0) * TAU).sin() * decay(u, 30.0) * 0.5 } else { 0.0 };
                    rumble + bubble
                }
            }), 0.4),
            torch: make_loop(render(6.0, 207, {
                let mut f = Svf::default();
                let mut g = Svf::default();
                let mut nz = Noise(91);
                move |_t, n| {
                    // Soft roar of the flame and sharp crackles.
                    let roar = f.run(n, 500.0, 0.7).low * 0.6;
                    let pop = if nz.white() > 0.9993 { 1.0 } else { 0.0 };
                    let crackle = g.run(pop * 6.0 + n * 0.02, 3000.0, 3.0).band;
                    roar + crackle
                }
            }), 0.3),
            heartbeat: make_loop(render(0.9, 211, {
                let mut a = Osc::default();
                move |t, _| {
                    let beat = |t0: f32| if t >= t0 { decay(t - t0, 28.0) } else { 0.0 };
                    a.sine(48.0) * (beat(0.0) + beat(0.22) * 0.7)
                }
            }), 0.02),
            multi: [0, 1, 2, 3].map(|k| stinger(k + 2)),
            spree: synth_room(1.6, 223, 1.4, 0.45, {
                let mut fm = Fm::default();
                let mut fm2 = Fm::default();
                move |t, _| {
                    // Two heavy low hits, then a rising swell.
                    let hit = |t0: f32| if t >= t0 { decay(t - t0, 5.0) } else { 0.0 };
                    let low = fm.run(73.4, 1.0, 3.0 * hit(0.0).max(hit(0.32))) * (hit(0.0) + hit(0.32));
                    let swell = fm2.run(146.8 * (1.0 + (t - 0.6).max(0.0) * 0.5), 2.0, 1.8) * ad((t - 0.6).max(0.0), 0.5, 2.5) * (t > 0.6) as u8 as f32;
                    drive(low + swell * 0.7, 1.6)
                }
            }),
            custom_fire: std::collections::HashMap::new(),
            modded: false,
            first_blood: synth_room(1.2, 227, 1.2, 0.4, {
                let mut fm = Fm::default();
                move |t, _| fm.run(110.0 * (1.0 - t * 0.2), 3.5, 4.0 * decay(t, 3.0)) * ad(t, 0.005, 3.0)
            }),
        }
    }

    /// Names mods can use to replace sounds (`sounds/<name>.wav`); weapon
    /// names (`railgun`, `machinegun`...) replace that weapon's fire sound.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const NAMES: &'static [&'static str] = &[
        "music", "wind", "lava", "torch", "heartbeat", "explosion", "combo", "jumppad", "teleport", "hit", "headshot", "kill",
        "pickup_weapon", "pickup_health", "pickup_mega", "pickup_armor", "step", "land", "jump", "hurt", "spree", "first_blood",
        "hammer_charge", "dry", "scope", "flak_shell", "rocket_fan", "shock_ball",
    ];

    /// Replace a sound by name. Returns false for an unknown name.
    pub fn set_named(&mut self, name: &str, s: Sound) -> bool {
        if let Some(w) = WeaponKind::parse(name) {
            self.custom_fire.insert(w, s);
            return true;
        }
        match name {
            "music" => self.music = s,
            "wind" => self.wind = s,
            "lava" => self.lava = s,
            "torch" => self.torch = s,
            "heartbeat" => self.heartbeat = s,
            "explosion" => self.explosion = Bank::single(s),
            "combo" => self.combo = s,
            "jumppad" => self.jumppad = s,
            "teleport" => self.teleport = s,
            "hit" => self.hit = s,
            "headshot" => self.headshot = s,
            "kill" => self.kill = s,
            "pickup_weapon" => self.pickup_weapon = s,
            "pickup_health" => self.pickup_health = s,
            "pickup_mega" => self.pickup_mega = s,
            "pickup_armor" => self.pickup_armor = s,
            "step" => self.step = Bank::single(s),
            "land" => self.land = s,
            "jump" => self.jump = s,
            "hurt" => self.hurt = Bank::single(s),
            "spree" => self.spree = s,
            "first_blood" => self.first_blood = s,
            "hammer_charge" => self.hammer_charge = s,
            "dry" => self.dry = s,
            "scope" => self.scope = s,
            "flak_shell" => self.flak_shell = s,
            "rocket_fan" => self.rocket_fan = s,
            "shock_ball" => self.shock_ball = s,
            _ => return false,
        }
        self.modded = true;
        true
    }

    /// Apply a server's mod sounds. Returns true if anything changed.
    pub fn apply_content(&mut self, content: &super::content::ModContent) -> bool {
        let mut changed = false;
        for (name, s) in content.sounds() {
            // Unknown names may still be used by weapons.cfg `sound = sounds/<name>.wav`.
            changed |= self.set_named(&name, s);
        }
        for w in WeaponKind::ALL {
            if let Some(s) = w.def().sound_file.and_then(|p| content.sound(p)) {
                self.custom_fire.insert(w, s);
                changed = true;
            }
        }
        self.modded |= changed;
        changed
    }

    /// The sound of `w` firing (primary or right-click).
    pub fn fire(&self, w: WeaponKind, alt: bool) -> &Sound {
        if !alt {
            if let Some(s) = self.custom_fire.get(&w) {
                return s;
            }
        }
        match (w.look(), alt) {
            (WeaponKind::Hammer, _) => self.hammer.get(),
            (WeaponKind::Machinegun, _) => self.machinegun.get(),
            (WeaponKind::Shotgun, _) => self.shotgun.get(),
            (WeaponKind::Flak, false) => self.flak.get(),
            (WeaponKind::Flak, true) => &self.flak_shell,
            (WeaponKind::Rocket, false) => self.rocket.get(),
            (WeaponKind::Rocket, true) => &self.rocket_fan,
            (WeaponKind::Grenade, _) => self.grenade.get(),
            (WeaponKind::Shock, false) => self.shock.get(),
            (WeaponKind::Shock, true) => &self.shock_ball,
            (WeaponKind::Lightning, _) => self.lightning.get(),
            (WeaponKind::Railgun, _) => &self.railgun,
            (WeaponKind::Translocator, _) => &self.transloc,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_are_finite_and_normalized() {
        let s = Sounds::new();
        for w in WeaponKind::ALL {
            for alt in [false, true] {
                let snd = s.fire(w, alt);
                assert!(snd.samples().iter().all(|x| x.is_finite()), "{w:?}");
                let peak = snd.samples().iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(peak > 0.5 && peak <= 0.91, "{w:?} peak {peak}");
            }
        }
    }

    #[test]
    fn banks_rotate() {
        let s = Sounds::new();
        let a = s.machinegun.get().samples().as_ptr();
        let b = s.machinegun.get().samples().as_ptr();
        assert_ne!(a, b);
    }

    #[test]
    fn loops_are_seamless_lengths() {
        let s = Sounds::new();
        assert!((s.music.duration() - 28.8).abs() < 0.05, "{}", s.music.duration());
        for l in [&s.music, &s.wind, &s.lava, &s.torch, &s.heartbeat] {
            let v = l.samples();
            assert!(v.iter().all(|x| x.is_finite()));
            // The loop point doesn't jump.
            assert!((v[0] - v[v.len() - 1]).abs() < 0.25, "{} vs {}", v[0], v[v.len() - 1]);
        }
    }

    /// `STRAFE_DUMP_SOUNDS=dir cargo test dump_sounds` writes every sound as a WAV file.
    #[test]
    fn dump_sounds() {
        let Ok(dir) = std::env::var("STRAFE_DUMP_SOUNDS") else { return };
        let s = Sounds::new();
        let _ = std::fs::create_dir_all(&dir);
        let mut all: Vec<(String, &Sound)> = Vec::new();
        for w in WeaponKind::ALL {
            all.push((format!("{w:?}"), s.fire(w, false)));
            all.push((format!("{w:?}_alt"), s.fire(w, true)));
        }
        for (name, snd) in [("music", &s.music), ("wind", &s.wind), ("lava", &s.lava), ("torch", &s.torch), ("heartbeat", &s.heartbeat), ("spree", &s.spree), ("first_blood", &s.first_blood), ("hammer_charge", &s.hammer_charge), ("explosion", s.explosion.get()), ("combo", &s.combo)] {
            all.push((name.to_string(), snd));
        }
        for (k, m) in s.multi.iter().enumerate() {
            all.push((format!("multi{}", k + 2), m));
        }
        for (name, snd) in all {
            let v = snd.samples();
            let mut bytes = Vec::with_capacity(44 + v.len() * 2);
            let data_len = (v.len() * 2) as u32;
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&(RATE as u32).to_le_bytes());
            bytes.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&data_len.to_le_bytes());
            for x in v {
                bytes.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
            }
            std::fs::write(format!("{dir}/{name}.wav"), bytes).unwrap();
        }
    }

    #[test]
    fn every_documented_sound_name_can_be_replaced() {
        let mut s = Sounds::new();
        let beep = Sound::from_samples(22050, vec![0.5; 100]);
        for name in Sounds::NAMES {
            assert!(s.set_named(name, beep.clone()), "{name}");
        }
        assert!(s.set_named("railgun", beep.clone()) && s.custom_fire.contains_key(&WeaponKind::Railgun));
        assert!(!s.set_named("nonsense", beep));
        assert!(s.modded);
    }
}
