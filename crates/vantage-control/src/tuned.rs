//! tuned over D-Bus. `switch_profile`, `profiles2` and `active_profile` are
//! `allow_active=yes` in tuned's polkit policy, so a desktop user can switch
//! profiles with no password. (tuned-ppd's power-profile switch, shown in the
//! desktop panel, maps onto the same daemon.)

use anyhow::{Result, bail};
use zbus::blocking::Connection;

const DEST: &str = "com.redhat.tuned";
const PATH: &str = "/Tuned";
const IFACE: &str = "com.redhat.tuned.control";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TunedState {
    pub active: String,
    /// (name, summary)
    pub profiles: Vec<(String, String)>,
}

pub fn read(system: &Connection) -> Result<TunedState> {
    let active: String =
        system.call_method(Some(DEST), PATH, Some(IFACE), "active_profile", &())?.body().deserialize()?;
    let profiles: Vec<(String, String)> =
        system.call_method(Some(DEST), PATH, Some(IFACE), "profiles2", &())?.body().deserialize()?;
    Ok(TunedState { active, profiles })
}

pub fn switch(system: &Connection, name: &str) -> Result<()> {
    let (ok, msg): (bool, String) = system
        .call_method(Some(DEST), PATH, Some(IFACE), "switch_profile", &(name,))?
        .body()
        .deserialize()?;
    if !ok {
        bail!("tuned refused: {msg}");
    }
    Ok(())
}

/// Profiles worth showing first; the rest go in "more".
pub fn is_common(name: &str) -> bool {
    matches!(
        name,
        "balanced"
            | "balanced-battery"
            | "powersave"
            | "throughput-performance"
            | "latency-performance"
            | "desktop"
            | "accelerator-performance"
    )
}
