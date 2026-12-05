//! System monitoring (btop-inspired). Owned by the System Monitoring workstream.
//!
//! * [`sampler`] – GUI-free background thread that reads the system via
//!   `sysinfo` (+ `/sys`, `/proc` where needed) and emits [`Snapshot`]s.
//! * [`store`]   – the GPUI entity that keeps the latest snapshot and the
//!   graph histories; every panel observes it.
//! * [`panels`]  – the dashboard panels.
//! * [`linux`]   – `/proc` + `/sys` readers sysinfo lacks (battery, GPU hwmon,
//!   meminfo breakdown, nice values). Fixture-tested.
//! * [`procctl`] – terminate/kill/renice, for the user's own processes only.
//!
//! Everything here runs as a normal user. Sensors that aren't exposed (e.g. no
//! hwmon driver, Intel GPU busy %, which needs perf privileges) show as
//! "unavailable" with a reason instead of failing.

pub mod linux;
pub mod panels;
pub mod procctl;
pub mod processes;
pub mod sampler;
pub mod store;

pub use sampler::{Demand, Snapshot, SysmonSettings};
pub use store::SysmonStore;

use gpui::App;

/// Starts the sampler and registers the sysmon panels.
pub fn init(cx: &mut App) {
    let store = SysmonStore::start(cx);
    panels::register(store, cx);
}
