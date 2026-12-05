//! `vantage-ui`: the shared design system and extension points.
//!
//! * [`theme`]  – colour/spacing/type tokens as a GPUI global (`cx.theme()`).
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
pub mod panel;
pub mod settings;
pub mod theme;
pub mod widgets;

pub use icons::{Assets, Icon};
pub use panel::{PanelDescriptor, PanelRegistry};
pub use settings::Settings;
pub use theme::{ActiveTheme, Theme};
