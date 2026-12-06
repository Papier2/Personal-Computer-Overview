//! CPU / GPU control. Owned by the lead thread until a workstream takes it.
//! Design and research: `docs/CONTROL-RESEARCH.md`.
//!
//! Tier 1 (plain user, no prompts):
//! * [`tuned`]    – switch tuned profiles over D-Bus (`com.redhat.tuned`).
//! * [`gamemode`] – list games in Feral GameMode, register a running game.
//! * [`affinity`] – pin your own processes (all threads) to a CPU set.
//! * [`cpufreq`]  – read-only CPU/GPU tuning state from sysfs, so locked
//!   controls still show real values.
//! * [`mangohud`] – last-session FPS from MangoHud's CSV logs.
//!
//! Tier 2 (via an existing root daemon the user installed):
//! * [`lact`]     – GPU power cap, performance level and fan presets through
//!   the LACT daemon socket, with LACT's confirm-or-auto-revert safety.
//!
//! Vantage never escalates privileges itself.

pub mod affinity;
pub mod cpufreq;
pub mod gamemode;
pub mod lact;
pub mod mangohud;
pub mod panels;
pub mod service;
pub mod tuned;

use gpui::App;

pub fn init(cx: &mut App) {
    let store = service::ControlStore::start(cx);
    panels::register(store, cx);
}
