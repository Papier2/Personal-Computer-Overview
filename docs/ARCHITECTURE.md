# Architecture

Owner: **Lead Architect / Integration** thread. Changes to anything marked
*shared contract* below go through the lead thread.

## Framework decision

**GPUI 0.2.x** (crates.io `gpui`, the framework behind Zed), plain, no component
library. Chosen over:

| | For | Against |
|---|---|---|
| **GPUI** ✔ | GPU-rendered (Vulkan/blade), native Wayland + X11, excellent text, retained mode with cheap repaints, used in production on Linux | Sparse docs, API churn between releases, ~5 min cold build |
| egui | Easiest, huge ecosystem | Immediate mode repaints everything; looks like a tool, hard to make "premium" |
| Iced | Clean Elm architecture | Slow release cadence (0.14, Dec 2025); custom canvas work is heavier |
| Slint | Polished, low RAM | UI in a separate `.slint` DSL; royalty-free licence requires attribution |

We avoid `gpui-component` because its current releases depend on a forked
`gpui-pre` crate rather than crates.io `gpui`.

## Workspace layout

```
crates/
  vantage-core     GUI-free: config, layout model + grid packing, History, bus types, formatting
  vantage-ui       GPUI design system: Theme, widgets, graphs, icons/Assets, PanelRegistry, Bus, Settings
  vantage-sysmon   System monitoring         (workstream: System Monitoring)
  vantage-player   Music library + playback  (workstream: Music Player)
  vantage-audio    Capture + visualisation   (workstream: Audio Visualisation)
  vantage-desktop  D-Bus/KDE controls        (workstream: Linux & KDE Integration)
  vantage-control  CPU/GPU tuning: tuned, GameMode, affinity, MangoHud, LACT (Lead; see docs/CONTROL-RESEARCH.md)
  vantage-app      Binary: windows, dashboard grid, mini window, toolbar (Lead + UI/UX)
```

Dependency direction is strictly downward: `app → {sysmon, player, audio, desktop, control} → ui → core`.
Feature crates **never depend on each other**; they talk through the bus.

## Shared contracts

1. **Module entry point** *(shared contract)*: each feature crate exports
   `pub fn init(cx: &mut gpui::App)`. It starts its background work and
   registers its panels. `vantage-app/src/main.rs` calls each once. That one
   line is the only place the app knows about a module.
2. **Panels** *(shared contract)* — `vantage_ui::panel`:
   `PanelRegistry::register(cx, PanelDescriptor::new(id, title, icon, (cols, rows), build))`.
   * `id` is namespaced (`sysmon.cpu`, `player.library`, `audio.spectrum`,
     `desktop.controls`), persisted in user configs: never rename without migration.
   * The view renders **content only**; the dashboard draws the card, title,
     drag handle and resize/hide controls.
   * Content must adapt to any size (`size_full`, flex, drop details when small).
   * The player registers the mini-player view via `PanelRegistry::register_mini`.
3. **Bus** *(shared contract)* — types in `vantage_core::bus`, live values in
   `vantage_ui::bus::Bus`:
   | Item | Writer | Readers |
   |---|---|---|
   | `NowPlaying` (`Entity<Option<_>>`) | player | mini-player, desktop (MPRIS), theme |
   | `AudioLevels` (`Entity<_>`) | audio | spectrum panels, audio-reactive accents |
   | `PlayerCommand` (`Bus::send`) | anyone | player (`Bus::take_player_commands`, once) |
   | album accent (`Bus::set_album_accent`) | player | theme |
   | pulse (`Bus::set_pulse`) | audio | theme/widgets |
4. **Settings** *(shared contract)* — `vantage_ui::Settings`. Core settings are
   typed in `vantage_core::config`. Module settings live in
   `[modules.<name>]` tables you own: `Settings::get(cx).module::<T>("player")`,
   `Settings::update(cx, |c| c.set_module("player", &t).unwrap())`. Use
   `#[serde(default)]` so old configs keep loading.
5. **Design system** — `vantage_ui::{theme, widgets, graph}`. Use theme tokens
   (`cx.theme()`), never literal colours. Numbers in `mono(..)`. Missing data →
   `widgets::unavailable("why")`. Graphs → `graph::AreaGraph` / `BarGrid`. New
   reusable widgets go in `vantage-ui` (UI/UX workstream owns it; others may add,
   but don't restyle existing ones).

## Threading model

* UI on GPUI's main thread. Never block it.
* Each module does I/O on its own OS thread(s) or the GPUI background executor
  and sends results through a `flume` channel to a GPUI entity, which calls
  `cx.notify()`. See `vantage-sysmon/src/store.rs` for the reference pattern.
* Samplers back off when nobody's listening (receiver dropped → thread exits).
* Animated views (visualiser) request frames only while audio is active.

## Workstream briefs

Each workstream owns **only its crate**. Touching another crate, `vantage-core`
or the shared contracts needs the lead thread. New dependencies go in the root
`[workspace.dependencies]` with a one-line reason in the PR.

* **System Monitoring** — `vantage-sysmon`. Reference implementation exists:
  sampler thread (`sampler.rs`), store with histories (`store.rs`), 7 panels
  (`panels.rs`). Next: per-core expanded view, multi-GPU, per-interface and
  per-disk breakdowns, process kill/renice for the user's own processes (SIGTERM
  via `sysinfo::Process::kill_with`, clearly refusing others), skip process scans
  when no process panel is visible, battery via `/sys/class/power_supply`.
* **Music Player** — `vantage-player`. Replace the command drain in `lib.rs`
  with a real engine: scan `~/Music` (+ configured dirs; `[modules.player]`),
  read tags/art (`lofty`), decode/play (`symphonia` + `cpal`/PipeWire, or
  `rodio`), queue/shuffle/repeat/playlists, file watching. Publish
  `NowPlaying` ~4×/s while playing; extract an accent from art. Own the
  library panels (`player.library`, `player.queue`) and the mini-player view.
* **Audio Visualisation** — `vantage-audio`. PipeWire capture of the default
  sink monitor (`pipewire` crate), FFT (`realfft`/`rustfft`), CAVA-style
  smoothing/gravity, bars + waveform + other styles, sensitivity/range
  settings. Publish `AudioLevels` and `Bus::set_pulse`. Provide a compact
  variant the mini-player can embed (expose a public view type).
* **UI/UX** — `vantage-ui` + `vantage-app/src/{dashboard,mini}.rs`. Theme
  presets/palettes, settings screen, animations, tooltips, smoother
  drag/resize (e.g. drag-to-resize edges), accessibility of contrast, layout
  presets incl. gaming. Coordinate any token rename with all threads.
* **Linux & KDE Integration** — `vantage-desktop`. D-Bus (`zbus`): MPRIS
  server bridging to the bus, volume/output device, brightness
  (`org.kde.Solid.PowerManagement`), battery (UPower), Wi-Fi (NetworkManager),
  Bluetooth (BlueZ), power profiles; packaging (RPM spec / Flatpak manifest);
  Steam game detection. Never call `sudo`/`pkexec` silently; show privileged
  actions as such.
* **CPU/GPU control** — `vantage-control` (panels `control.cpu`, `control.gpu`,
  `control.gaming`). Tier 1: tuned profiles over D-Bus, GameMode register by
  PID, `sched_setaffinity` on own processes, read-only cpufreq/amdgpu sysfs,
  MangoHud CSV summaries. Tier 2: LACT daemon socket (`/run/lactd.sock`) for
  GPU power cap, perf level and fan presets; every change goes through LACT's
  5-second confirm window (Keep/Revert, auto-revert). No own root helper.

## Conventions

* Rust 2024 edition, `cargo fmt` (see `rustfmt.toml`), no warnings on `main`.
* Branch per workstream (`sysmon/…`, `player/…`, `audio/…`, `ui/…`,
  `desktop/…`), PR into `main`; lead merges. `main` must always build and pass
  `cargo test --workspace`.
* GUI-free logic gets unit tests; keep it out of `render` so it's testable.
* `log` for diagnostics (`RUST_LOG=debug cargo run`), never `println!`.
* Pinned: `sysinfo = "=0.40.2"` and `libc` 0.2.177 in `Cargo.lock`, because
  libc ≥ 0.2.191 removed `ENOATTR`, which breaks `xattr` 0.2 (via gpui). Don't
  `cargo update` libc until that's fixed upstream.
