//! The Lothlorien reverb engine.
//!
//! Pure DSP with no plugin-framework types, so it can be unit tested on its own.
//!
//! Signal path:
//!
//! ```text
//! in ─┬─────────────────────────────────────────────────────────── dry ──┐
//!     └─ tape echo ─ pre-delay ─┬─ early reflections ────────────┐       │
//!                               └─ diffusers ─ 8-line FDN tank ──┴─ wet ─┴─ out
//!                                      ▲              │
//!                                      └── shimmer ◄──┘   (pitch-shifted regeneration)
//! ```
//!
//! The `ethereal` macro bends most of the other controls at once: it stretches the decay and
//! size, thickens diffusion and modulation, brings in shimmer and pulls the early reflections
//! out, so a single automatable knob travels from a practical room to an endless wash.

use std::f32::consts::{FRAC_PI_2, TAU};

pub const NUM_LINES: usize = 8;

/// Tank delay times in milliseconds at a size scale of 1. Mutually prime-ish so the echo
/// density builds quickly without obvious periodicity.
const LINE_MS: [f32; NUM_LINES] = [31.7, 37.9, 43.3, 47.1, 53.9, 59.3, 67.1, 73.3];
/// Lengths of the allpass that sits inside each tank loop ("bloom").
const LOOP_AP_MS: [f32; NUM_LINES] = [7.3, 9.1, 11.9, 13.3, 15.7, 17.9, 20.3, 22.7];
/// Input diffuser lengths per channel.
const DIFF_MS: [[f32; 4]; 2] = [[4.77, 3.59, 12.73, 9.31], [5.11, 3.89, 11.83, 8.97]];
/// Early reflection taps per channel: (milliseconds, gain).
const ER_TAPS: [[(f32, f32); 6]; 2] = [
    [(7.1, 0.80), (13.3, -0.62), (19.9, 0.55), (29.3, -0.42), (41.9, 0.33), (58.7, -0.25)],
    [(8.9, 0.78), (11.7, -0.64), (23.1, 0.52), (31.9, -0.40), (46.3, 0.31), (61.3, -0.24)],
];

/// How hard each input channel is pushed into each tank line.
const INJECT: f32 = 0.5;
const MAX_PREDELAY_S: f32 = 0.5;
const MAX_ECHO_S: f32 = 2.0;
const SHIMMER_WINDOW_S: f32 = 0.09;

/// Everything the engine needs to know, in plain units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineParams {
    /// Dry/wet balance, 0..1.
    pub mix: f32,
    /// The practical → ethereal macro, 0..1.
    pub ethereal: f32,
    /// Room size, 0..1.
    pub size: f32,
    /// RT60 in seconds.
    pub decay: f32,
    pub predelay_ms: f32,
    /// Early reflection level, 0..1.
    pub early: f32,
    pub diffusion: f32,
    /// Density / slow build inside the tank, 0..1.
    pub bloom: f32,
    pub mod_depth: f32,
    pub mod_rate_hz: f32,
    /// In-loop damping corner frequencies.
    pub high_cut_hz: f32,
    pub low_cut_hz: f32,
    /// Pitch-shifted regeneration amount, 0..1.
    pub shimmer: f32,
    pub shimmer_semitones: f32,
    pub echo_time_ms: f32,
    /// 0..1.1; above 1 the echo self-oscillates into soft saturation.
    pub echo_feedback: f32,
    pub echo_level: f32,
    /// How much the dry signal pushes the wet signal down, 0..1.
    pub duck: f32,
    /// Stereo width of the wet signal, 0..2.
    pub width: f32,
    pub freeze: bool,
    /// Linear output gain.
    pub output_gain: f32,
}

impl Default for EngineParams {
    fn default() -> Self {
        Self {
            mix: 0.35,
            ethereal: 0.0,
            size: 0.5,
            decay: 2.2,
            predelay_ms: 12.0,
            early: 0.3,
            diffusion: 0.7,
            bloom: 0.3,
            mod_depth: 0.25,
            mod_rate_hz: 0.6,
            high_cut_hz: 9000.0,
            low_cut_hz: 80.0,
            shimmer: 0.0,
            shimmer_semitones: 12.0,
            echo_time_ms: 350.0,
            echo_feedback: 0.35,
            echo_level: 0.0,
            duck: 0.0,
            width: 1.0,
            freeze: false,
            output_gain: 1.0,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// A power-of-two circular buffer. Read first, then write: `at(d)` is the input `d` samples ago.
struct Delay {
    buf: Vec<f32>,
    mask: usize,
    w: usize,
}

impl Delay {
    fn new(min_len: usize) -> Self {
        let n = (min_len + 8).next_power_of_two();
        Self {
            buf: vec![0.0; n],
            mask: n - 1,
            w: 0,
        }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
    }

    #[inline]
    fn write(&mut self, x: f32) {
        self.buf[self.w] = x;
        self.w = (self.w + 1) & self.mask;
    }

    #[inline]
    fn at(&self, d: usize) -> f32 {
        self.buf[self.w.wrapping_sub(d) & self.mask]
    }

    /// Linear interpolation. `d` must be at least 1.
    #[inline]
    fn read_lin(&self, d: f32) -> f32 {
        let i = d as usize;
        let f = d - i as f32;
        let a = self.at(i);
        let b = self.at(i + 1);
        a + (b - a) * f
    }

    /// Cubic Hermite interpolation. `d` must be at least 2.
    #[inline]
    fn read_cubic(&self, d: f32) -> f32 {
        let i = d as usize;
        let x = d - i as f32;
        let y0 = self.at(i - 1);
        let y1 = self.at(i);
        let y2 = self.at(i + 1);
        let y3 = self.at(i + 2);
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * x + c2) * x + c1) * x + y1
    }
}

/// Schroeder allpass with a variable length.
struct Allpass {
    d: Delay,
}

impl Allpass {
    fn new(max_len: usize) -> Self {
        Self {
            d: Delay::new(max_len + 4),
        }
    }

    #[inline]
    fn process(&mut self, x: f32, len: f32, g: f32) -> f32 {
        let z = self.d.read_lin(len);
        let w = x - g * z;
        self.d.write(w);
        z + g * w
    }
}

/// One-pole smoother for control values.
#[derive(Clone, Copy, Default)]
struct Sm {
    cur: f32,
    tgt: f32,
}

impl Sm {
    #[inline]
    fn next(&mut self, c: f32) -> f32 {
        self.cur += (self.tgt - self.cur) * c;
        self.cur
    }

    fn snap(&mut self) {
        self.cur = self.tgt;
    }
}

/// RBJ lowpass, transposed direct form II.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn lowpass(sr: f32, fc: f32, q: f32) -> Self {
        let w = TAU * (fc / sr).min(0.45);
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - c) * 0.5 / a0,
            b1: (1.0 - c) / a0,
            b2: (1.0 - c) * 0.5 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn clear(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Two crossfading read heads sweeping a delay line: the classic delay-line pitch shifter.
struct PitchShifter {
    d: Delay,
    phase: f32,
    win: f32,
}

impl PitchShifter {
    fn new(sr: f32, phase: f32) -> Self {
        let win = SHIMMER_WINDOW_S * sr;
        Self {
            d: Delay::new(win as usize + 8),
            phase,
            win,
        }
    }

    #[inline]
    fn process(&mut self, x: f32, ratio: f32) -> f32 {
        // The delay has to shrink by (ratio - 1) samples per sample to read `ratio` times faster.
        self.phase += (1.0 - ratio) / self.win;
        self.phase -= self.phase.floor();
        let p1 = self.phase;
        let mut p2 = p1 + 0.5;
        if p2 >= 1.0 {
            p2 -= 1.0;
        }
        // Hann windows half a cycle apart sum to one, and are silent where a head wraps.
        let g1 = 0.5 - 0.5 * (TAU * p1).cos();
        let g2 = 1.0 - g1;
        let out =
            self.d.read_lin(2.0 + p1 * self.win) * g1 + self.d.read_lin(2.0 + p2 * self.win) * g2;
        self.d.write(x);
        out
    }
}

#[inline]
fn fast_tanh(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

/// Coefficient for a one-pole lowpass with the given corner frequency.
#[inline]
fn pole(fc: f32, sr: f32) -> f32 {
    1.0 - (-TAU * (fc / sr).min(0.49)).exp()
}

/// Coefficient for a one-pole smoother with the given time constant.
#[inline]
fn glide(ms: f32, sr: f32) -> f32 {
    1.0 - (-1.0 / (ms * 0.001 * sr)).exp()
}

/// In-place 8-point fast Walsh-Hadamard transform, scaled to be orthonormal (lossless).
#[inline]
fn hadamard8(v: &mut [f32; NUM_LINES]) {
    let mut h = 1;
    while h < NUM_LINES {
        let mut i = 0;
        while i < NUM_LINES {
            for j in i..i + h {
                let a = v[j];
                let b = v[j + h];
                v[j] = a + b;
                v[j + h] = a - b;
            }
            i += h * 2;
        }
        h *= 2;
    }
    for x in v.iter_mut() {
        *x *= 0.353_553_4;
    }
}

// ---------------------------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------------------------

pub struct Engine {
    sr: f32,
    /// Jump straight to the targets on the next `set_params` (after construction or a reset).
    snap: bool,
    c_fast: f32,
    c_len: f32,

    dry: Sm,
    wet: Sm,
    late: Sm,
    early: Sm,
    inject: Sm,
    shimmer: Sm,
    diff_g: Sm,
    bloom_g: Sm,
    echo_fb: Sm,
    echo_level: Sm,
    width: Sm,
    out_gain: Sm,
    duck: Sm,
    mod_depth: Sm,
    lp_a: Sm,
    hp_b: Sm,

    pre: [Delay; 2],
    pre_len: Sm,
    er: [Delay; 2],
    er_scale: Sm,
    diff: [[Allpass; 4]; 2],
    diff_len: [[f32; 4]; 2],

    lines: [Delay; NUM_LINES],
    line_len: [Sm; NUM_LINES],
    fb: [Sm; NUM_LINES],
    loop_ap: [Allpass; NUM_LINES],
    ap_len: [Sm; NUM_LINES],
    lp: [f32; NUM_LINES],
    hp: [f32; NUM_LINES],
    lfo_phase: [f32; NUM_LINES],
    lfo_inc: [f32; NUM_LINES],

    shifters: [PitchShifter; 2],
    shim_lp: [Biquad; 2],
    shim_hp: [f32; 2],
    shim_hp_c: f32,
    shim_fb: [f32; 2],
    ratio: f32,

    echo: [Delay; 2],
    echo_len: Sm,
    echo_lp: [f32; 2],
    echo_hp: [f32; 2],
    echo_lp_c: f32,
    echo_hp_c: f32,
    wow_phase: f32,
    wow_inc: f32,
    wow_depth: f32,

    env: f32,
    env_att: f32,
    env_rel: f32,
}

impl Engine {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8000.0);
        let ms = |m: f32| (m * 0.001 * sr) as usize;

        let mut diff_len = [[0.0; 4]; 2];
        for c in 0..2 {
            for k in 0..4 {
                diff_len[c][k] = (DIFF_MS[c][k] * 0.001 * sr).round().max(1.0);
            }
        }
        let mut lfo_phase = [0.0; NUM_LINES];
        for (i, p) in lfo_phase.iter_mut().enumerate() {
            *p = i as f32 / NUM_LINES as f32;
        }

        Self {
            sr,
            snap: true,
            c_fast: glide(20.0, sr),
            c_len: glide(120.0, sr),

            dry: Sm::default(),
            wet: Sm::default(),
            late: Sm::default(),
            early: Sm::default(),
            inject: Sm::default(),
            shimmer: Sm::default(),
            diff_g: Sm::default(),
            bloom_g: Sm::default(),
            echo_fb: Sm::default(),
            echo_level: Sm::default(),
            width: Sm::default(),
            out_gain: Sm::default(),
            duck: Sm::default(),
            mod_depth: Sm::default(),
            lp_a: Sm::default(),
            hp_b: Sm::default(),

            pre: std::array::from_fn(|_| Delay::new((MAX_PREDELAY_S * sr) as usize + 8)),
            pre_len: Sm::default(),
            er: std::array::from_fn(|_| Delay::new(ms(110.0))),
            er_scale: Sm::default(),
            diff: std::array::from_fn(|_| std::array::from_fn(|_| Allpass::new(ms(16.0)))),
            diff_len,

            lines: std::array::from_fn(|_| Delay::new(ms(240.0))),
            line_len: [Sm::default(); NUM_LINES],
            fb: [Sm::default(); NUM_LINES],
            loop_ap: std::array::from_fn(|_| Allpass::new(ms(40.0))),
            ap_len: [Sm::default(); NUM_LINES],
            lp: [0.0; NUM_LINES],
            hp: [0.0; NUM_LINES],
            lfo_phase,
            lfo_inc: [0.0; NUM_LINES],

            shifters: [PitchShifter::new(sr, 0.0), PitchShifter::new(sr, 0.37)],
            shim_lp: [Biquad::lowpass(sr, 4500.0, 0.707); 2],
            shim_hp: [0.0; 2],
            shim_hp_c: pole(140.0, sr),
            shim_fb: [0.0; 2],
            ratio: 2.0,

            echo: std::array::from_fn(|_| Delay::new((MAX_ECHO_S * sr) as usize + ms(10.0))),
            echo_len: Sm::default(),
            echo_lp: [0.0; 2],
            echo_hp: [0.0; 2],
            echo_lp_c: pole(4200.0, sr),
            echo_hp_c: pole(110.0, sr),
            wow_phase: 0.0,
            wow_inc: 0.43 / sr,
            wow_depth: 0.0004 * sr,

            env: 0.0,
            env_att: glide(3.0, sr),
            env_rel: glide(280.0, sr),
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sr
    }

    /// Silence everything without reallocating.
    pub fn reset(&mut self) {
        for d in self.pre.iter_mut().chain(&mut self.er).chain(&mut self.lines).chain(&mut self.echo)
        {
            d.clear();
        }
        for ap in self.diff.iter_mut().flatten().chain(&mut self.loop_ap) {
            ap.d.clear();
        }
        for s in &mut self.shifters {
            s.d.clear();
        }
        for b in &mut self.shim_lp {
            b.clear();
        }
        self.lp = [0.0; NUM_LINES];
        self.hp = [0.0; NUM_LINES];
        self.shim_hp = [0.0; 2];
        self.shim_fb = [0.0; 2];
        self.echo_lp = [0.0; 2];
        self.echo_hp = [0.0; 2];
        self.env = 0.0;
        self.snap = true;
    }

    /// Update the control targets. Cheap enough to call every few dozen samples; the engine
    /// glides to the new values on its own.
    pub fn set_params(&mut self, p: &EngineParams) {
        let sr = self.sr;
        let m = p.ethereal.clamp(0.0, 1.0);
        let m2 = m * m;
        let toward = |v: f32, amount: f32| {
            let v = v.clamp(0.0, 1.0);
            v + (1.0 - v) * amount
        };

        // The macro: what "more ethereal" means for every other control.
        let size = toward(p.size, 0.6 * m);
        let decay = (p.decay.max(0.05) * (1.0 + 5.0 * m2)).min(120.0);
        let diffusion = toward(p.diffusion, 0.8 * m);
        let bloom = toward(p.bloom, 0.8 * m);
        let mod_depth = toward(p.mod_depth, 0.7 * m);
        let shimmer = toward(p.shimmer, 0.6 * m2);
        let early = p.early.clamp(0.0, 1.0) * (1.0 - m);
        let low_cut = (p.low_cut_hz * (1.0 + 1.5 * m)).clamp(10.0, 2000.0);
        let mix = toward(p.mix, 0.5 * m2);

        // Tank geometry. Targets are whole samples so a still tank is lossless.
        let scale = 0.25 + 2.75 * size.powf(1.5);
        let ap_scale = 0.5 + size;
        let mut total = 0.0;
        for i in 0..NUM_LINES {
            let line = (LINE_MS[i] * 0.001 * sr * scale).round();
            let ap = (LOOP_AP_MS[i] * 0.001 * sr * ap_scale).round().max(1.0);
            self.line_len[i].tgt = line;
            self.ap_len[i].tgt = ap;
            let lap = line + ap;
            total += lap;
            self.fb[i].tgt = if p.freeze {
                1.0
            } else {
                (-6.907_755 * lap / (decay * sr)).exp()
            };
        }
        let total_s = total / sr;

        // Wet loudness: steady-state tank power grows with decay / total delay, so compensate
        // fully for size and partly for decay.
        self.late.tgt = (total_s / 0.5).sqrt() * (2.0 / decay.clamp(0.2, 30.0)).powf(0.25);
        self.early.tgt = early * 0.7;
        self.er_scale.tgt = 0.4 + 1.2 * size;

        // Shimmer: re-inject at most ~64% of the energy the tank loses, so the loop stays stable
        // however long the decay is.
        let stable = (13.8 * total_s / (decay * NUM_LINES as f32 * INJECT * INJECT)).sqrt();
        self.shimmer.tgt = if p.freeze {
            0.0
        } else {
            shimmer * 0.8 * stable.min(1.0)
        };
        self.ratio = 2.0_f32.powf(p.shimmer_semitones / 12.0).clamp(0.25, 4.0);

        self.inject.tgt = if p.freeze { 0.0 } else { INJECT };
        self.diff_g.tgt = 0.72 * diffusion;
        self.bloom_g.tgt = 0.68 * bloom;

        // Modulation: hold the pitch deviation roughly constant as the rate changes.
        let rate = p.mod_rate_hz.clamp(0.02, 8.0);
        self.mod_depth.tgt = mod_depth * 0.0016 / rate.max(0.25) * sr;
        for i in 0..NUM_LINES {
            self.lfo_inc[i] = rate * (0.8 + 0.4 * i as f32 / (NUM_LINES - 1) as f32) / sr;
        }

        // Damping is bypassed while frozen so the held sound does not die away.
        self.lp_a.tgt = if p.freeze { 1.0 } else { pole(p.high_cut_hz.max(200.0), sr) };
        self.hp_b.tgt = if p.freeze { 0.0 } else { pole(low_cut, sr) };

        self.pre_len.tgt = 2.0 + p.predelay_ms.clamp(0.0, MAX_PREDELAY_S * 1000.0) * 0.001 * sr;
        self.echo_len.tgt = (p.echo_time_ms.clamp(1.0, MAX_ECHO_S * 1000.0) * 0.001 * sr).max(8.0);
        self.echo_fb.tgt = p.echo_feedback.clamp(0.0, 1.1);
        self.echo_level.tgt = p.echo_level.clamp(0.0, 1.0);

        self.dry.tgt = (mix * FRAC_PI_2).cos();
        self.wet.tgt = (mix * FRAC_PI_2).sin();
        self.width.tgt = p.width.clamp(0.0, 2.0);
        self.duck.tgt = p.duck.clamp(0.0, 1.0);
        self.out_gain.tgt = p.output_gain;

        if self.snap {
            self.snap = false;
            for s in [
                &mut self.dry,
                &mut self.wet,
                &mut self.late,
                &mut self.early,
                &mut self.inject,
                &mut self.shimmer,
                &mut self.diff_g,
                &mut self.bloom_g,
                &mut self.echo_fb,
                &mut self.echo_level,
                &mut self.width,
                &mut self.out_gain,
                &mut self.duck,
                &mut self.mod_depth,
                &mut self.lp_a,
                &mut self.hp_b,
                &mut self.pre_len,
                &mut self.er_scale,
                &mut self.echo_len,
            ] {
                s.snap();
            }
            for s in self.line_len.iter_mut().chain(&mut self.ap_len).chain(&mut self.fb) {
                s.snap();
            }
        }
    }

    /// Process one stereo sample.
    #[inline]
    pub fn process(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        let cf = self.c_fast;
        let cl = self.c_len;
        let input = [in_l, in_r];

        // Envelope of the dry signal, for ducking.
        let peak = in_l.abs().max(in_r.abs());
        let c = if peak > self.env { self.env_att } else { self.env_rel };
        self.env += (peak - self.env) * c;

        // --- Tape echo -------------------------------------------------------------------
        let echo_len = self.echo_len.next(cl * 0.5);
        let echo_fb = self.echo_fb.next(cf);
        let echo_level = self.echo_level.next(cf);
        self.wow_phase += self.wow_inc;
        self.wow_phase -= self.wow_phase.floor();
        let wow = (TAU * self.wow_phase).sin() * self.wow_depth;
        let mut echo_out = [0.0; 2];
        for c in 0..2 {
            let sign = if c == 0 { 1.0 } else { -1.0 };
            let tap = self.echo[c].read_cubic((echo_len + wow * sign).max(2.0));
            self.echo_lp[c] += (tap - self.echo_lp[c]) * self.echo_lp_c;
            self.echo_hp[c] += (self.echo_lp[c] - self.echo_hp[c]) * self.echo_hp_c;
            let filtered = self.echo_lp[c] - self.echo_hp[c];
            self.echo[c].write(fast_tanh(input[c] + filtered * echo_fb));
            echo_out[c] = filtered * echo_level;
        }

        // --- Pre-delay, early reflections and diffusion --------------------------------------
        let pre_len = self.pre_len.next(cl);
        let er_scale = self.er_scale.next(cl) * 0.001 * self.sr;
        let diff_g = self.diff_g.next(cf);
        let shimmer = self.shimmer.next(cf);
        let mut early = [0.0; 2];
        let mut feed = [0.0; 2];
        for c in 0..2 {
            let delayed = self.pre[c].read_cubic(pre_len);
            self.pre[c].write(input[c] + echo_out[c]);

            for &(ms, gain) in &ER_TAPS[c] {
                early[c] += self.er[c].read_lin(1.0 + ms * er_scale) * gain;
            }
            self.er[c].write(delayed);

            // Shimmer is crossed over so the regeneration spreads across the stereo field.
            let mut x = delayed + self.shim_fb[1 - c] * shimmer;
            for k in 0..4 {
                x = self.diff[c][k].process(x, self.diff_len[c][k], diff_g);
            }
            feed[c] = x;
        }

        // --- Tank ----------------------------------------------------------------------------
        let mod_depth = self.mod_depth.next(cf);
        let lp_a = self.lp_a.next(cf);
        let hp_b = self.hp_b.next(cf);
        let bloom_g = self.bloom_g.next(cf);
        let inject = self.inject.next(cf);

        let mut v = [0.0; NUM_LINES];
        for i in 0..NUM_LINES {
            self.lfo_phase[i] += self.lfo_inc[i];
            self.lfo_phase[i] -= self.lfo_phase[i].floor();
            let lfo = (TAU * self.lfo_phase[i]).sin() * mod_depth;
            let len = self.line_len[i].next(cl);
            v[i] = self.lines[i].read_cubic((len + lfo).max(2.0));
        }

        let tank_l = (v[0] - v[2] + v[4] - v[6]) * 0.5;
        let tank_r = (v[1] - v[3] + v[5] - v[7]) * 0.5;

        hadamard8(&mut v);
        for i in 0..NUM_LINES {
            let mut x = v[i] * self.fb[i].next(cf);
            self.lp[i] += (x - self.lp[i]) * lp_a;
            x = self.lp[i];
            self.hp[i] += (x - self.hp[i]) * hp_b;
            x -= self.hp[i];
            x = self.loop_ap[i].process(x, self.ap_len[i].next(cl), bloom_g);
            let sign = if i & 2 == 0 { 1.0 } else { -1.0 };
            x += feed[i & 1] * inject * sign;
            // Safety net only; the maths above keeps normal signals far below this.
            if !x.is_finite() {
                x = 0.0;
            }
            self.lines[i].write(x.clamp(-32.0, 32.0));
        }

        // --- Shimmer regeneration (heard on the next sample) ---------------------------------
        let tank = [tank_l, tank_r];
        for c in 0..2 {
            let lp = self.shim_lp[c].process(tank[c]);
            self.shim_hp[c] += (lp - self.shim_hp[c]) * self.shim_hp_c;
            self.shim_fb[c] = self.shifters[c].process(lp - self.shim_hp[c], self.ratio);
        }

        // --- Output --------------------------------------------------------------------------
        let late = self.late.next(cf);
        let early_g = self.early.next(cf);
        let wet_l = tank_l * late + early[0] * early_g + echo_out[0];
        let wet_r = tank_r * late + early[1] * early_g + echo_out[1];

        let width = self.width.next(cf);
        let mid = (wet_l + wet_r) * 0.5;
        let side = (wet_l - wet_r) * 0.5 * width;

        let duck = 1.0 / (1.0 + self.duck.next(cf) * 10.0 * self.env);
        let wet = self.wet.next(cf) * duck;
        let dry = self.dry.next(cf);
        let gain = self.out_gain.next(cf);

        (
            (in_l * dry + (mid + side) * wet) * gain,
            (in_r * dry + (mid - side) * wet) * gain,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// Deterministic white noise in -1..1.
    struct Noise(u32);
    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
        }
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    fn db(x: f32) -> f32 {
        20.0 * x.max(1e-12).log10()
    }

    /// Run `burst_s` of noise then silence, returning the left output for `total_s`.
    fn render(p: &EngineParams, burst_s: f32, total_s: f32, amp: f32) -> Vec<f32> {
        let mut e = Engine::new(SR);
        let mut noise = Noise(12345);
        let n = (total_s * SR) as usize;
        let burst = (burst_s * SR) as usize;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            if i % 32 == 0 {
                e.set_params(p);
            }
            let (x, y) = if i < burst {
                (noise.next() * amp, noise.next() * amp)
            } else {
                (0.0, 0.0)
            };
            let (l, r) = e.process(x, y);
            assert!(l.is_finite() && r.is_finite(), "non-finite output at sample {i}");
            out.push(l);
        }
        out
    }

    fn wet_only() -> EngineParams {
        EngineParams {
            mix: 1.0,
            early: 0.0,
            mod_depth: 0.0,
            ..EngineParams::default()
        }
    }

    #[test]
    fn hadamard_is_lossless() {
        let mut v = [0.3, -1.0, 0.5, 2.0, -0.7, 0.1, 0.9, -0.2];
        let before: f32 = v.iter().map(|x| x * x).sum();
        hadamard8(&mut v);
        let after: f32 = v.iter().map(|x| x * x).sum();
        assert!((before - after).abs() < 1e-4);
    }

    #[test]
    fn dry_passes_through_at_zero_mix() {
        let p = EngineParams {
            mix: 0.0,
            ..EngineParams::default()
        };
        let mut e = Engine::new(SR);
        e.set_params(&p);
        let mut noise = Noise(7);
        for _ in 0..4800 {
            let x = noise.next();
            let (l, _) = e.process(x, x);
            assert!((l - x).abs() < 1e-5);
        }
    }

    #[test]
    fn decay_time_matches_the_control() {
        for &t in &[1.0_f32, 3.0] {
            let p = EngineParams {
                decay: t,
                high_cut_hz: 20_000.0,
                low_cut_hz: 10.0,
                ..wet_only()
            };
            let out = render(&p, 0.25, 0.35 + t, 0.5);
            let w = (0.1 * SR) as usize;
            let a = (0.35 * SR) as usize;
            let b = out.len() - w;
            let drop = db(rms(&out[a..a + w])) - db(rms(&out[b..b + w]));
            // Between the two windows `t - 0.1` seconds pass, so expect about 60 dB * that / t.
            let expected = 60.0 * (t - 0.1) / t;
            println!("decay {t}s: dropped {drop:.1} dB, expected {expected:.1} dB");
            assert!((drop - expected).abs() < 10.0, "decay {t}: {drop} vs {expected}");
        }
    }

    #[test]
    fn wet_level_is_sensible_across_sizes_and_decays() {
        for &(size, decay) in &[(0.1_f32, 0.6_f32), (0.5, 2.2), (0.9, 8.0), (1.0, 30.0)] {
            let p = EngineParams {
                size,
                decay,
                ..wet_only()
            };
            let secs = (decay * 1.5).min(12.0);
            let out = render(&p, secs, secs, 0.25);
            let tail = &out[out.len() / 2..];
            let level = db(rms(tail)) - db(0.25 / 3.0_f32.sqrt());
            println!("size {size} decay {decay}: wet is {level:+.1} dB relative to the input");
            assert!(level > -18.0 && level < 9.0, "wet level {level} dB out of range");
        }
    }

    #[test]
    fn extreme_settings_stay_bounded() {
        for &semis in &[12.0_f32, 7.0, 24.0, -12.0] {
            let p = EngineParams {
                mix: 1.0,
                ethereal: 1.0,
                size: 1.0,
                decay: 60.0,
                diffusion: 1.0,
                bloom: 1.0,
                mod_depth: 1.0,
                mod_rate_hz: 5.0,
                high_cut_hz: 20_000.0,
                low_cut_hz: 20.0,
                shimmer: 1.0,
                shimmer_semitones: semis,
                echo_time_ms: 120.0,
                echo_feedback: 1.1,
                echo_level: 1.0,
                width: 2.0,
                ..EngineParams::default()
            };
            let out = render(&p, 20.0, 40.0, 1.0);
            let peak = out.iter().fold(0.0_f32, |a, v| a.max(v.abs()));
            let late = rms(&out[out.len() - (2.0 * SR) as usize..]);
            println!("shimmer {semis:+} st: peak {:.1} dB, final rms {:.1} dB", db(peak), db(late));
            assert!(peak < 16.0, "peak {peak} too hot with shimmer at {semis} semitones");
        }
    }

    #[test]
    fn shimmer_adds_energy_above_the_source() {
        // A 440 Hz tone into an octave-up shimmer should put energy around 880 Hz. The shifter
        // smears the partial into sidebands, so measure a band rather than one bin.
        let band = |out: &[f32], centre: f32| {
            // RBJ constant-peak bandpass, Q = 6, run twice for steeper skirts.
            let w = TAU * centre / SR;
            let alpha = w.sin() / 12.0;
            let a0 = 1.0 + alpha;
            let (b0, b2) = (alpha / a0, -alpha / a0);
            let (a1, a2) = (-2.0 * w.cos() / a0, (1.0 - alpha) / a0);
            let mut x: Vec<f32> = out.to_vec();
            for _ in 0..2 {
                let (mut z1, mut z2) = (0.0_f32, 0.0_f32);
                for v in x.iter_mut() {
                    let y = b0 * *v + z1;
                    z1 = -a1 * y + z2;
                    z2 = b2 * *v - a2 * y;
                    *v = y;
                }
            }
            rms(&x[x.len() / 4..])
        };
        let run = |shimmer: f32| {
            let p = EngineParams {
                shimmer,
                decay: 6.0,
                high_cut_hz: 16_000.0,
                ..wet_only()
            };
            let mut e = Engine::new(SR);
            let n = (4.0 * SR) as usize;
            let mut out = Vec::with_capacity(n / 2);
            for i in 0..n {
                if i % 32 == 0 {
                    e.set_params(&p);
                }
                let x = (TAU * 440.0 * i as f32 / SR).sin() * 0.25;
                let (l, _) = e.process(x, x);
                if i >= n / 2 {
                    out.push(l);
                }
            }
            (band(&out, 440.0), band(&out, 880.0))
        };
        let (base_dry, octave_dry) = run(0.0);
        let (base_wet, octave_wet) = run(0.8);
        println!(
            "no shimmer: 440 Hz {:.1} dB, 880 Hz {:.1} dB; shimmer: 440 Hz {:.1} dB, 880 Hz {:.1} dB",
            db(base_dry),
            db(octave_dry),
            db(base_wet),
            db(octave_wet)
        );
        assert!(octave_wet > octave_dry * 10.0, "shimmer added no octave");
        assert!(db(octave_wet) > db(base_wet) - 30.0, "octave is too quiet to hear");
    }

    #[test]
    fn freeze_holds_the_tail() {
        let mut e = Engine::new(SR);
        let mut p = EngineParams {
            decay: 1.0,
            ..wet_only()
        };
        let mut noise = Noise(99);
        let mut out = Vec::new();
        let n = (6.0 * SR) as usize;
        for i in 0..n {
            if i == (0.5 * SR) as usize {
                p.freeze = true;
            }
            if i % 32 == 0 {
                e.set_params(&p);
            }
            let x = if i < (0.5 * SR) as usize { noise.next() * 0.5 } else { 0.0 };
            out.push(e.process(x, x).0);
        }
        let w = (0.5 * SR) as usize;
        let early = db(rms(&out[(1.0 * SR) as usize..(1.0 * SR) as usize + w]));
        let late = db(rms(&out[n - w..]));
        println!("frozen: {early:.1} dB at 1 s, {late:.1} dB at 5.5 s");
        // A 1 s decay would have fallen ~270 dB by now; frozen it should barely move.
        assert!(early - late < 3.0);
    }

    #[test]
    fn reset_silences_the_engine() {
        let p = wet_only();
        let mut e = Engine::new(SR);
        let mut noise = Noise(3);
        for i in 0..24_000 {
            if i % 32 == 0 {
                e.set_params(&p);
            }
            let x = noise.next();
            e.process(x, x);
        }
        e.reset();
        e.set_params(&p);
        for _ in 0..24_000 {
            let (l, r) = e.process(0.0, 0.0);
            assert_eq!((l, r), (0.0, 0.0));
        }
    }

    #[test]
    fn other_sample_rates_work() {
        for &sr in &[44_100.0_f32, 96_000.0, 192_000.0] {
            let mut e = Engine::new(sr);
            let p = EngineParams {
                size: 1.0,
                predelay_ms: 500.0,
                echo_time_ms: 2000.0,
                echo_level: 0.5,
                ethereal: 1.0,
                ..EngineParams::default()
            };
            let mut noise = Noise(5);
            for i in 0..(sr as usize) {
                if i % 32 == 0 {
                    e.set_params(&p);
                }
                let x = noise.next();
                let (l, r) = e.process(x, x);
                assert!(l.is_finite() && r.is_finite());
            }
        }
    }
}
