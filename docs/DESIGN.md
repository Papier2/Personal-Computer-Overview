# Design system

Owner: **UI/UX** workstream (`crates/vantage-ui`, `vantage-app/src/{dashboard,mini}.rs`).

## Using it from a module

* Colours: `cx.theme()` tokens only, never literals. `t.accent` follows album
  art; `t.chart[0]` is always the accent, `t.chart[1..]` are fixed per palette.
* Graphs: `graph::AreaGraph` follows the user's graph style
  (Smooth / Linear / Line / Bars) automatically. Only call `.style(..)` when a
  specific look is essential.
* Audio-reactive accents: `t.accent_pulsed()` (respects the "React to audio"
  setting). Only use it in views that already repaint with the audio.
* Size-aware panels: `vantage_ui::Measured` (`size.probe()` inside a
  `relative()` parent, then `size.w()`, `size.is_compact()`).
* Tinted backgrounds: `t.accent_wash()`.
* Widgets: `stat`, `kv`, `meter`, `chip`, `icon_button`, `unavailable`,
  plus `tooltip("text")` (use as `.tooltip(tooltip("…"))`), `segmented`,
  `toggle`, `swatch`, `setting_row`, `section`.

## Palettes

Four families, each with a dark and a light variant: **Midnight** (cool
blue-violet, default), **Graphite** (neutral), **Abyss** (deep teal),
**Ember** (warm). A unit test checks contrast on every surface: body text ≥ 7:1,
muted ≥ 4.5:1, faint ≥ 2.5:1 (captions only).

The accent (configured or album art) passes through
`palette::readable_accent`: grey covers get a saturation floor, and lightness is
pushed until it reaches 3:1 against cards, keeping the hue. Album-art changes
cross-fade over ~400 ms (instant when animations are off).

## Preferences

Design-system prefs live in `[modules.ui]` (`prefs::UiPrefs`): `palette`,
`graph_style`, `animations`, `auto_density`, `mini_visualizer`. Core
appearance (mode, accent, dynamic accent, audio reactive, opacity) stays in
`[appearance]`. After changing either, call `vantage_ui::theme::apply(cx)`
(`UiPrefs::update` does it for you).

## Dashboard

* Settings sheet (gear): theme, palette, accent, opacity, graph style,
  density (Auto / Compact / Roomy), columns, layout presets, motion, mini-player.
* Layout presets (`presets.rs`): Overview, Compact, Monitor, Music,
  Gaming sidebar, Wall. Ids of panels not registered yet (e.g. `player.queue`)
  are kept and appear once a module registers them.
* Edit mode (grip): drag header → reorder, drag corner → resize (snaps at
  half a cell), × hides, + adds.
* Focus: double-click a header, or its hover button, to fill the window with
  one panel.
* Auto density switches to compact below 760 px of window width.

## Mini-player window

The frame (not the content, which `vantage-player` owns) is tinted toward the
accent, shows a faint spectrum from `Bus::audio` behind the content (if
enabled and audio is captured), glows with the beat when audio-reactive, and
has a hover resize grip since KWin gives borderless windows no frame.

## Motion rules

Short (≤ 200 ms for UI, ≤ 400 ms for colour), ease-out, never looping, and
off entirely when `animations = false`.
