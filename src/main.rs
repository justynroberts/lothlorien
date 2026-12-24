//! Standalone build, handy for trying the plugin without a host:
//! `cargo run --release` (add `-- --help` for audio device options).

use nih_plug::prelude::*;

fn main() {
    nih_export_standalone::<lothlorien::Lothlorien>();
}
