//! Lothlorien: a reverb that travels from practical rooms to totally ethereal washes.

pub mod dsp;
mod editor;
pub mod presets;

use std::sync::{Arc, RwLock};

use nih_plug::prelude::*;
use nih_plug_egui::EguiState;

use dsp::{Engine, EngineParams};

/// Control values are re-read this often; the engine glides between them.
const CONTROL_BLOCK: usize = 32;

pub struct Lothlorien {
    params: Arc<LothlorienParams>,
    engine: Engine,
}

/// What the shimmer adds on each trip round the tank.
#[derive(Enum, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Interval {
    #[id = "oct-up"]
    #[name = "Octave up"]
    OctaveUp,
    #[id = "fifth-up"]
    #[name = "Fifth up"]
    FifthUp,
    #[id = "oct-fifth"]
    #[name = "Octave and fifth"]
    OctaveAndFifth,
    #[id = "two-oct"]
    #[name = "Two octaves"]
    TwoOctaves,
    #[id = "oct-down"]
    #[name = "Octave down"]
    OctaveDown,
}

impl Interval {
    pub fn semitones(self) -> f32 {
        match self {
            Interval::OctaveUp => 12.0,
            Interval::FifthUp => 7.0,
            Interval::OctaveAndFifth => 19.0,
            Interval::TwoOctaves => 24.0,
            Interval::OctaveDown => -12.0,
        }
    }
}

#[derive(Params)]
pub struct LothlorienParams {
    #[persist = "editor-state"]
    pub editor_state: Arc<EguiState>,
    /// Name of the preset last loaded or saved, shown in the browser.
    #[persist = "preset-name"]
    pub preset_name: Arc<RwLock<String>>,
    /// Editor theme: true for dark.
    #[persist = "dark-theme"]
    pub dark_theme: Arc<RwLock<bool>>,

    #[id = "mix"]
    pub mix: FloatParam,
    #[id = "ethereal"]
    pub ethereal: FloatParam,

    #[id = "size"]
    pub size: FloatParam,
    #[id = "decay"]
    pub decay: FloatParam,
    #[id = "predelay"]
    pub predelay: FloatParam,
    #[id = "early"]
    pub early: FloatParam,

    #[id = "diffusion"]
    pub diffusion: FloatParam,
    #[id = "bloom"]
    pub bloom: FloatParam,
    #[id = "mod_depth"]
    pub mod_depth: FloatParam,
    #[id = "mod_rate"]
    pub mod_rate: FloatParam,

    #[id = "high_cut"]
    pub high_cut: FloatParam,
    #[id = "low_cut"]
    pub low_cut: FloatParam,
    #[id = "width"]
    pub width: FloatParam,
    #[id = "duck"]
    pub duck: FloatParam,

    #[id = "shimmer"]
    pub shimmer: FloatParam,
    #[id = "interval"]
    pub interval: EnumParam<Interval>,

    #[id = "echo_time"]
    pub echo_time: FloatParam,
    #[id = "echo_fb"]
    pub echo_feedback: FloatParam,
    #[id = "echo_level"]
    pub echo_level: FloatParam,

    #[id = "freeze"]
    pub freeze: BoolParam,
    #[id = "gain"]
    pub gain: FloatParam,
}

fn percent(name: &str, default: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max })
        .with_unit("%")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}

fn hertz(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(
        name,
        default,
        FloatRange::Skewed {
            min,
            max,
            factor: FloatRange::skew_factor(-2.0),
        },
    )
    .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
    .with_string_to_value(formatters::s2v_f32_hz_then_khz())
}

fn millis(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(
        name,
        default,
        FloatRange::Skewed {
            min,
            max,
            factor: FloatRange::skew_factor(-1.5),
        },
    )
    .with_unit(" ms")
    .with_value_to_string(formatters::v2s_f32_rounded(0))
}

impl Default for LothlorienParams {
    fn default() -> Self {
        let d = EngineParams::default();
        Self {
            editor_state: EguiState::from_size(editor::WIDTH, editor::HEIGHT),
            preset_name: Arc::new(RwLock::new(String::from("Clearing"))),
            dark_theme: Arc::new(RwLock::new(true)),

            mix: percent("Mix", d.mix, 1.0),
            ethereal: percent("Ethereal", d.ethereal, 1.0),

            size: percent("Size", d.size, 1.0),
            decay: FloatParam::new(
                "Decay",
                d.decay,
                FloatRange::Skewed {
                    min: 0.1,
                    max: 60.0,
                    factor: FloatRange::skew_factor(-2.0),
                },
            )
            .with_unit(" s")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),
            predelay: millis("Pre-delay", d.predelay_ms, 0.0, 500.0),
            early: percent("Early", d.early, 1.0),

            diffusion: percent("Diffusion", d.diffusion, 1.0),
            bloom: percent("Bloom", d.bloom, 1.0),
            mod_depth: percent("Drift depth", d.mod_depth, 1.0),
            mod_rate: FloatParam::new(
                "Drift rate",
                d.mod_rate_hz,
                FloatRange::Skewed {
                    min: 0.05,
                    max: 5.0,
                    factor: FloatRange::skew_factor(-1.5),
                },
            )
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            high_cut: hertz("High cut", d.high_cut_hz, 500.0, 20_000.0),
            low_cut: hertz("Low cut", d.low_cut_hz, 20.0, 1000.0),
            width: percent("Width", d.width, 2.0),
            duck: percent("Duck", d.duck, 1.0),

            shimmer: percent("Shimmer", d.shimmer, 1.0),
            interval: EnumParam::new("Shimmer interval", Interval::OctaveUp),

            echo_time: millis("Echo time", d.echo_time_ms, 10.0, 2000.0),
            echo_feedback: percent("Echo feedback", d.echo_feedback, 1.1),
            echo_level: percent("Echo level", d.echo_level, 1.0),

            freeze: BoolParam::new("Freeze", d.freeze),
            gain: FloatParam::new("Output", 0.0, FloatRange::Linear { min: -24.0, max: 12.0 })
                .with_unit(" dB")
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
        }
    }
}

impl LothlorienParams {
    fn engine_params(&self) -> EngineParams {
        EngineParams {
            mix: self.mix.value(),
            ethereal: self.ethereal.value(),
            size: self.size.value(),
            decay: self.decay.value(),
            predelay_ms: self.predelay.value(),
            early: self.early.value(),
            diffusion: self.diffusion.value(),
            bloom: self.bloom.value(),
            mod_depth: self.mod_depth.value(),
            mod_rate_hz: self.mod_rate.value(),
            high_cut_hz: self.high_cut.value(),
            low_cut_hz: self.low_cut.value(),
            shimmer: self.shimmer.value(),
            shimmer_semitones: self.interval.value().semitones(),
            echo_time_ms: self.echo_time.value(),
            echo_feedback: self.echo_feedback.value(),
            echo_level: self.echo_level.value(),
            duck: self.duck.value(),
            width: self.width.value(),
            freeze: self.freeze.value(),
            output_gain: util::db_to_gain(self.gain.value()),
        }
    }
}

impl Default for Lothlorien {
    fn default() -> Self {
        Self {
            params: Arc::new(LothlorienParams::default()),
            engine: Engine::new(48_000.0),
        }
    }
}

impl Plugin for Lothlorien {
    const NAME: &'static str = "Lothlorien";
    const VENDOR: &'static str = "justynroberts";
    const URL: &'static str = "https://github.com/justynroberts/lothlorien";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(self.params.clone())
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl InitContext<Self>,
    ) -> bool {
        if (self.engine.sample_rate() - buffer_config.sample_rate).abs() > 0.5 {
            self.engine = Engine::new(buffer_config.sample_rate);
        }
        true
    }

    fn reset(&mut self) {
        self.engine.reset();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let samples = buffer.samples();
        let channels = buffer.as_slice();
        if channels.len() < 2 {
            return ProcessStatus::Normal;
        }
        let (left, right) = channels.split_at_mut(1);
        let (left, right) = (&mut left[0], &mut right[0]);

        let mut start = 0;
        while start < samples {
            let end = (start + CONTROL_BLOCK).min(samples);
            self.engine.set_params(&self.params.engine_params());
            for i in start..end {
                let (l, r) = self.engine.process(left[i], right[i]);
                left[i] = l;
                right[i] = r;
            }
            start = end;
        }

        // Tails can be a minute long, or endless when frozen.
        ProcessStatus::KeepAlive
    }
}

impl ClapPlugin for Lothlorien {
    const CLAP_ID: &'static str = "com.justynroberts.lothlorien";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("A reverb that travels from practical rooms to totally ethereal washes");
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Reverb,
        ClapFeature::Delay,
    ];
}

impl Vst3Plugin for Lothlorien {
    const VST3_CLASS_ID: [u8; 16] = *b"LothlorienRvrb01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb, Vst3SubCategory::Delay];
}

nih_export_clap!(Lothlorien);
nih_export_vst3!(Lothlorien);
