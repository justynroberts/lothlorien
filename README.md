# Lothlorien

A reverb plugin (VST3 and CLAP) that travels from practical rooms to totally ethereal washes.

![Lothlorien in its dark theme](docs/dark.png)

One control, the path from **Practical** to **Ethereal**, bends the whole engine at once: it
stretches decay and size, thickens diffusion and drift, brings in shimmer and pulls the early
reflections out. Leave it at the left for rooms, plates and halls that sit in a mix. Push it
right, or automate it, for endless pitch-climbing clouds. The panel changes colour as you go.

## What is in it

- **Tank**: an 8-line feedback delay network with a lossless Hadamard mix, modulated delay
  lines, in-loop damping and an allpass per line for density ("Bloom").
- **Shimmer**: pitch-shifted regeneration (octave up, fifth up, octave and fifth, two octaves,
  octave down), scaled so the loop stays stable however long the decay is.
- **Echo**: a tape-style delay in front of the tank with wow, band-limited feedback and soft
  saturation. It self-oscillates above 100% feedback without blowing up.
- **Early reflections**, pre-delay, stereo width, ducking against the dry signal, and a freeze
  switch that holds whatever is ringing.
- **81 factory presets** in 12 groups, from "Booth" to "No ground at all".
- **Your own presets**: type a name, press Save preset. They are plain JSON files in
  `Documents/Lothlorien/Presets` and show up under "Yours" in the menu.
- **All 21 parameters are automatable**, and loading a preset goes through the host, so it is
  recorded and undoable like any other edit. The host also saves the full state with your project.
- Light and dark themes. The choice is saved with the plugin state.

![Lothlorien in its light theme, most of the way to ethereal](docs/light.png)

## Controls

| Section | Controls |
|---|---|
| Path | Practical to Ethereal macro |
| Space | Size, Decay (0.1 to 60 s), Pre-delay, Early |
| Texture | Diffusion, Bloom, Drift depth, Drift rate |
| Tone | High cut, Low cut (both inside the tank, so they shape how the tail decays), Width, Duck |
| Shimmer | Amount, Interval |
| Echo | Time, Feedback, Level |
| Output | Mix, Output, Freeze tail |

Drag a dial up or down. Hold Shift for fine steps. Double-click to reset.

## Build

You need [Rust](https://rustup.rs). Then:

```
cargo xtask bundle lothlorien --release
```

This writes `Lothlorien.vst3`, `Lothlorien.clap` and a standalone `Lothlorien.exe` to
`target/bundled`. Copy the `.vst3` folder to `C:\Program Files\Common Files\VST3` (or your
platform's VST3 folder) and rescan in your host.

On Windows with the GNU Rust toolchain (`x86_64-pc-windows-gnu`) a full MinGW-w64 must be on
`PATH`, because Rust needs its `dlltool` and `as`. `winget install BrechtSanders.WinLibs.POSIX.UCRT`
provides one. The MSVC toolchain needs nothing extra.

Run the tests (decay accuracy, stability at extreme settings, freeze, preset validation) with:

```
cargo test --release
```

Try it without a host:

```
cargo run --release -- --backend dummy
```

## Preset files

```json
{
  "name": "Golden wood",
  "category": "Ethereal",
  "params": { "mix": 0.5, "ethereal": 0.6, "decay": 6.0, "shimmer": 0.25 }
}
```

Percentages are 0 to 1, times are in ms (Decay in seconds), frequencies in Hz, Output in dB,
Freeze is 0 or 1 and the shimmer interval is its position in the menu, counting from 0. Anything
left out loads at its default. Parameter ids are listed in `src/lib.rs`.

## Licence

GPL-3.0-or-later. The plugin is built with [NIH-plug](https://github.com/robbert-vdh/nih-plug),
whose VST3 bindings are GPL-3.0.
