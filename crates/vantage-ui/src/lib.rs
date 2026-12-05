//! `vantage-ui`: the shared design system and extension points.
//!
//! * [`theme`]  – colour/spacing/type tokens as a GPUI global (`cx.theme()`).
//! * [`palette`] – palette families, accent presets, contrast maths.
//! * [`prefs`]  – design-system preferences (`[modules.ui]`): palette, graph style…
//! * [`measure`] – `Measured`, a size probe for panels that adapt to their size.
//! * [`presets`] – named dashboard layouts (Overview, Monitor, Music, Gaming…).
//! * [`settings_sheet`] – the appearance/layout settings view.
//! * [`widgets`] – small composable pieces (stat, meter, chip, icon button).
//! * [`graph`]  – canvas-drawn live graphs (area, sparkline, bars) with hover.
//! * [`icons`]  – built-in SVG icon set + the app's `AssetSource`.
//! * [`panel`]  – the panel registry every module registers its panels with.
//! * [`bus`]    – live cross-module state (now playing, audio levels, player
//!   commands) as GPUI entities.
//!
//! Workstream crates depend on this crate; this crate never depends on them.

pub mod bus;
pub mod graph;
pub mod icons;
pub mod measure;
pub mod palette;
pub mod panel;
pub mod prefs;
pub mod presets;
pub mod settings;
pub mod settings_sheet;
pub mod theme;
pub mod widgets;

pub use icons::{Assets, Icon};
pub use measure::Measured;
pub use panel::{PanelDescriptor, PanelRegistry};
pub use prefs::{GraphStyle, UiPrefs};
pub use settings::Settings;
pub use theme::{ActiveTheme, Theme};
