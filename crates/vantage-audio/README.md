# vantage-audio

CAVA-style audio visualiser for Vantage. Owned by the Audio Visualisation workstream.

## How it works

```
PipeWire stream (capture.rs) ─▶ SampleRing ─▶ analysis thread @`fps` Hz, default 30 (engine.rs + dsp.rs) ─▶ AudioStore ─▶ Bus + views
```

* **Capture**: one PipeWire input stream with `stream.capture.sink = true`, so
  WirePlumber links it to the monitor of the *default output*. It follows the
  output when you switch devices in KDE, needs no root and no PulseAudio
  modules, and reconnects with back-off if PipeWire restarts. Asks for F32 at
  the graph's native rate, downmixes to mono.
* **Analysis** (`dsp.rs`, GUI-free, unit-tested): 4096-point Hann FFT,
  log-spaced bars between `low_hz` and `high_hz`, +2.5 dB/oct tilt so treble
  isn't idle, 60 dB display range, auto-sensitivity (fast down / ~4 dB/s up,
  held through pauses), smoothed rise + gravity fall, optional "monstercat"
  neighbour smoothing, RMS level, bass and a beat pulse, and a waveform that
  starts at a rising zero crossing so the scope trace holds still.
* **Publishing**: only while audio is active, plus one resting frame. When
  nothing plays the analysis thread skips the FFT (a timer tick and a lock).

## Panels

| id | default | notes |
|---|---|---|
| `audio.spectrum` | Bars | hover: style, gradient, sensitivity −/+, Auto/Fixed |
| `audio.wave` | Scope | oscilloscope |
| `audio.compact` | Mirrored | no controls, ≤24 bars; for the mini-player |
| `audio.mic` | Mirrored | spectrum of the default microphone (see below) |

Styles: **Bars** (peak caps), **Mirrored**, **Curve**, **Wave packet** (bass in
the centre, treble to both edges, mirrored and tapered), **Scope**.
Gradients: Accent (follows the app accent and album art), Aurora, Sunset,
Ocean, Ember, Mono, Custom. Audio-reactive brightening follows the app-wide
"React to audio" setting.

Embedding the compact view without depending on this crate:

```rust
if let Some(p) = PanelRegistry::get(cx, "audio.compact") { let view = (p.build)(window, cx); }
```

## Settings (`[modules.audio]`)

`enabled`, `bars` (48), `low_hz` (30), `high_hz` (16000), `sensitivity` (1.0),
`auto_sensitivity` (true), `smoothing` (0.45), `gravity` (1.0), `monstercat`
(0), `style`, `styles` (per panel), `gradient`, `custom_gradient`
(`["#22d3ee", ...]`), `peaks`, `target` (PipeWire node name to capture instead
of the default output), `fps` (30; 10–60, the visualiser frame rate while audio
plays: each frame repaints the window, so lower values mean less CPU/GPU and
compositor work). `mic_enabled` (true), `mic_target` (input node name;
empty = default microphone). Everything applies live, including source changes.

## Microphone panel

`audio.mic` runs its own capture of the default PipeWire source (no
`stream.capture.sink`, so WirePlumber links it to the default microphone). It
is a normal user-session recording stream: no root, and KDE shows its usual
"microphone in use" indicator. The stream is opened **only while the panel is
visible on the dashboard** and closed within ~200 ms of hiding it; it never
writes to the bus, so audio-reactive colours keep following the speakers. Not
in any preset: add it with `+`. Check it headless with
`cargo run -p vantage-audio --example probe -- 5 --mic`.

## Checking capture without the GUI

```sh
cargo run -p vantage-audio --example probe   # play music; prints text bars
```

## Limitations

* Needs a running PipeWire + WirePlumber session (default on Nobara).
* The app's stream shows in KDE's audio applet as a recording stream named
  "Vantage audio visualizer"; Plasma may show its microphone indicator even
  though only the output monitor is captured.
* Built with `--no-default-features` (no libpipewire), the panels show
  "Built without PipeWire support".
