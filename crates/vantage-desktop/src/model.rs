//! GUI-free state and commands for the desktop module.
//!
//! Every section is an [`Avail`]: either the data, or a short human reason why
//! it isn't available on this machine ("No battery", "BlueZ not running"…), so
//! panels can always say *why* something is missing.

use std::time::Duration;

/// Data, or the reason it's unavailable.
pub type Avail<T> = Result<T, String>;

/// Whether an action can run, as reported by the service that performs it
/// (logind `CanSuspend`, NetworkManager `GetPermissions`, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Permission {
    /// Allowed for this user without asking.
    #[default]
    Yes,
    /// Allowed, but polkit will ask for a password first.
    NeedsAuth,
    /// Not allowed or not supported here.
    No,
}

impl Permission {
    /// Parses the strings logind and NetworkManager use.
    pub fn parse(s: &str) -> Self {
        match s {
            "yes" => Self::Yes,
            "challenge" | "auth" => Self::NeedsAuth,
            _ => Self::No,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesktopState {
    pub audio: Avail<AudioState>,
    pub displays: Avail<Vec<DisplayBrightness>>,
    pub battery: Avail<Battery>,
    pub wifi: Avail<Wifi>,
    pub bluetooth: Avail<Bluetooth>,
    pub power_profiles: Avail<PowerProfiles>,
    pub power: PowerCaps,
    /// Battery-powered peripherals reported by UPower (mice, headsets, pads).
    pub peripherals: Vec<Peripheral>,
    /// Last error from a command, shown briefly in the panel.
    pub last_error: Option<String>,
}

impl Default for DesktopState {
    fn default() -> Self {
        let loading = || "Loading…".to_string();
        Self {
            audio: Err(loading()),
            displays: Err(loading()),
            battery: Err(loading()),
            wifi: Err(loading()),
            bluetooth: Err(loading()),
            power_profiles: Err(loading()),
            power: PowerCaps::default(),
            peripherals: Vec::new(),
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioState {
    /// Output devices (PipeWire sinks).
    pub sinks: Vec<Sink>,
    /// `name` of the default sink.
    pub default_sink: String,
}

impl AudioState {
    pub fn default_sink(&self) -> Option<&Sink> {
        self.sinks.iter().find(|s| s.name == self.default_sink)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sink {
    pub name: String,
    pub description: String,
    /// 0.0..=1.5 (PipeWire allows boosting past 100%).
    pub volume: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayBrightness {
    /// Backend-specific id used when setting it.
    pub id: String,
    pub label: String,
    pub brightness: u32,
    pub max: u32,
}

impl DisplayBrightness {
    pub fn fraction(&self) -> f32 {
        if self.max == 0 { 0.0 } else { self.brightness as f32 / self.max as f32 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeState {
    Charging,
    Discharging,
    Full,
    Empty,
    NotCharging,
    Unknown,
}

impl ChargeState {
    /// UPower `State` enum.
    pub fn from_upower(v: u32) -> Self {
        match v {
            1 | 5 => Self::Charging,
            2 | 6 => Self::Discharging,
            3 => Self::Empty,
            4 => Self::Full,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Charging => "charging",
            Self::Discharging => "on battery",
            Self::Full => "full",
            Self::Empty => "empty",
            Self::NotCharging => "not charging",
            Self::Unknown => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub percent: f32,
    pub state: ChargeState,
    /// Time to empty (discharging) or to full (charging), when UPower knows it.
    pub time_left: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Peripheral {
    pub name: String,
    pub kind: &'static str,
    pub percent: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wifi {
    /// False on machines without a Wi-Fi card (the panel then just shows the
    /// wired connection).
    pub has_adapter: bool,
    pub enabled: bool,
    /// Hardware (rfkill) switch; when false the software toggle can't help.
    pub hardware_enabled: bool,
    pub toggle: Permission,
    /// Name of the primary connection (SSID or wired profile name).
    pub connection: Option<String>,
    pub connection_type: Option<String>,
    /// 0..=100 for the active access point.
    pub strength: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bluetooth {
    pub adapter_path: String,
    pub powered: bool,
    pub devices: Vec<BtDevice>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BtDevice {
    pub name: String,
    /// BlueZ icon name, e.g. `audio-headset`, `input-mouse`.
    pub icon: String,
    pub connected: bool,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PowerProfiles {
    pub active: String,
    pub available: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
    Suspend,
    Hibernate,
    Logout,
    Reboot,
    PowerOff,
}

impl PowerAction {
    pub const ALL: [PowerAction; 6] =
        [Self::Lock, Self::Suspend, Self::Hibernate, Self::Logout, Self::Reboot, Self::PowerOff];

    pub fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock",
            Self::Suspend => "Sleep",
            Self::Hibernate => "Hibernate",
            Self::Logout => "Log out",
            Self::Reboot => "Restart",
            Self::PowerOff => "Shut down",
        }
    }

    /// Actions that end the session need a second click in the UI.
    pub fn needs_confirm(self) -> bool {
        matches!(self, Self::Logout | Self::Reboot | Self::PowerOff)
    }
}

/// What logind says about each power action for this user.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PowerCaps {
    pub suspend: Option<Permission>,
    pub hibernate: Option<Permission>,
    pub reboot: Option<Permission>,
    pub power_off: Option<Permission>,
}

impl PowerCaps {
    /// `None` = unknown (logind unreachable); lock and logout are always allowed.
    pub fn get(&self, a: PowerAction) -> Option<Permission> {
        match a {
            PowerAction::Lock | PowerAction::Logout => Some(Permission::Yes),
            PowerAction::Suspend => self.suspend,
            PowerAction::Hibernate => self.hibernate,
            PowerAction::Reboot => self.reboot,
            PowerAction::PowerOff => self.power_off,
        }
    }
}

/// Requests from the UI to the desktop service thread.
#[derive(Debug, Clone, PartialEq)]
pub enum DesktopCommand {
    /// 0.0..=1.0 for the default output.
    SetVolume(f32),
    ToggleMute,
    SetDefaultSink(String),
    SetBrightness {
        display: String,
        value: u32,
    },
    SetWifi(bool),
    SetBluetooth(bool),
    SetPowerProfile(String),
    Power(PowerAction),
    LaunchGame(u32),
    Refresh,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_parse() {
        assert_eq!(Permission::parse("yes"), Permission::Yes);
        assert_eq!(Permission::parse("challenge"), Permission::NeedsAuth);
        assert_eq!(Permission::parse("auth"), Permission::NeedsAuth);
        assert_eq!(Permission::parse("na"), Permission::No);
        assert_eq!(Permission::parse("no"), Permission::No);
    }

    #[test]
    fn lock_always_allowed() {
        let caps = PowerCaps::default();
        assert_eq!(caps.get(PowerAction::Lock), Some(Permission::Yes));
        assert_eq!(caps.get(PowerAction::Reboot), None);
    }
}
