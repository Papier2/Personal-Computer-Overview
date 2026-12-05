//! `vantage-core`: GUI-free building blocks shared by every crate.
//!
//! Nothing in here depends on GPUI, so backend code (samplers, decoders,
//! analysers) can be unit-tested headless and fast.
//!
//! * [`config`]  – persisted settings (`~/.config/vantage/config.toml`).
//! * [`layout`]  – the dashboard layout model (which panels, where, how big).
//! * [`history`] – fixed-size ring buffers for live graphs.
//! * [`bus`]     – plain data types that cross module boundaries
//!   (now-playing info, audio levels, player commands).
//! * [`format`]  – human-readable formatting helpers (bytes, rates, durations).

pub mod bus;
pub mod config;
pub mod format;
pub mod history;
pub mod layout;

pub use config::AppConfig;
pub use history::History;
