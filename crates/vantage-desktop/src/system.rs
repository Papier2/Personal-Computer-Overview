//! Readers and actions for the freedesktop/KDE services, all as the logged-in
//! user. Nothing here uses sudo/pkexec. Where a service consults polkit (Wi-Fi
//! toggle, reboot, …) we *ask it* whether the action is allowed and show that
//! in the UI, and calls use `interactive = true` so polkit can show its own
//! password prompt instead of us ever handling credentials.
//!
//! | Feature          | Service (bus)                                   |
//! |------------------|-------------------------------------------------|
//! | Brightness       | `org.kde.ScreenBrightness` (session, Plasma ≥ 6.2), fallback logind `Session.SetBrightness` + `/sys/class/backlight` |
//! | Battery, devices | `org.freedesktop.UPower` (system)               |
//! | Wi-Fi            | `org.freedesktop.NetworkManager` (system)       |
//! | Bluetooth        | `org.bluez` (system)                            |
//! | Power profiles   | `org.freedesktop.UPower.PowerProfiles` / `net.hadess.PowerProfiles` (system) |
//! | Power actions    | `org.kde.Shutdown` (session), `org.freedesktop.login1` (system) |

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::dbus::{all_props, get, is_missing_service, prop, set_prop, short_error};
use crate::model::*;

fn unavailable(e: anyhow::Error, missing: &str) -> String {
    if is_missing_service(&e) { missing.to_string() } else { short_error(&e) }
}

// ---------------------------------------------------------------- brightness

const KDE_BR: &str = "org.kde.ScreenBrightness";
const KDE_BR_PATH: &str = "/org/kde/ScreenBrightness";

pub fn read_brightness(session: Option<&Connection>) -> Avail<Vec<DisplayBrightness>> {
    if let Some(conn) = session {
        match read_kde_brightness(conn) {
            Ok(d) if !d.is_empty() => return Ok(d),
            Ok(_) => {}
            Err(e) => log::debug!("KDE brightness unavailable: {e:#}"),
        }
    }
    let d = read_sysfs_backlights(Path::new("/sys/class/backlight"));
    if d.is_empty() {
        Err("No adjustable display (external monitors need DDC/CI support in Plasma)".into())
    } else {
        Ok(d)
    }
}

fn read_kde_brightness(conn: &Connection) -> Result<Vec<DisplayBrightness>> {
    let names: Vec<String> = prop(conn, KDE_BR, KDE_BR_PATH, KDE_BR, "DisplaysDBusNames")?;
    let mut out = Vec::new();
    for name in names {
        let path = format!("{KDE_BR_PATH}/{name}");
        let p = all_props(conn, KDE_BR, &path, "org.kde.ScreenBrightness.Display")?;
        out.push(DisplayBrightness {
            id: format!("kde:{name}"),
            label: get::<String>(&p, "Label").unwrap_or_else(|| name.clone()),
            brightness: get::<i32>(&p, "Brightness").unwrap_or(0).max(0) as u32,
            max: get::<i32>(&p, "MaxBrightness").unwrap_or(0).max(0) as u32,
        });
    }
    Ok(out)
}

/// Reads `/sys/class/backlight/*` (world-readable). Writing needs logind.
pub fn read_sysfs_backlights(root: &Path) -> Vec<DisplayBrightness> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|s| s.trim().parse::<u32>().ok());
    let mut out: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            Some(DisplayBrightness {
                label: "Built-in display".into(),
                brightness: read(&dir.join("brightness"))?,
                max: read(&dir.join("max_brightness")).filter(|m| *m > 0)?,
                id: format!("sys:{name}"),
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn set_brightness(
    session: Option<&Connection>,
    system: Option<&Connection>,
    id: &str,
    value: u32,
) -> Result<()> {
    if let Some(name) = id.strip_prefix("kde:") {
        let conn = session.context("no session bus")?;
        let path = format!("{KDE_BR_PATH}/{name}");
        // flags 0x1 = SuppressIndicator: our own slider is the indicator.
        conn.call_method(
            Some(KDE_BR),
            path.as_str(),
            Some("org.kde.ScreenBrightness.Display"),
            "SetBrightness",
            &(value as i32, 1u32),
        )?;
        return Ok(());
    }
    if let Some(name) = id.strip_prefix("sys:") {
        // logind lets the active session's user set backlight brightness
        // without root (systemd ≥ 243).
        let conn = system.context("no system bus")?;
        conn.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            "SetBrightness",
            &("backlight", name, value),
        )?;
        return Ok(());
    }
    bail!("unknown display {id}")
}

// ------------------------------------------------------------------- UPower

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_DEV: &str = "org.freedesktop.UPower.Device";

pub fn read_battery(system: &Connection) -> Avail<Battery> {
    let p = all_props(system, UPOWER, "/org/freedesktop/UPower/devices/DisplayDevice", UPOWER_DEV)
        .map_err(|e| unavailable(e, "UPower not running"))?;
    // DisplayDevice Type 2 = battery; desktops report Type 0 / IsPresent false.
    if !get::<bool>(&p, "IsPresent").unwrap_or(false) || get::<u32>(&p, "Type") != Some(2) {
        return Err("No battery".into());
    }
    let state = ChargeState::from_upower(get::<u32>(&p, "State").unwrap_or(0));
    let secs = match state {
        ChargeState::Charging => get::<i64>(&p, "TimeToFull"),
        ChargeState::Discharging => get::<i64>(&p, "TimeToEmpty"),
        _ => None,
    };
    Ok(Battery {
        percent: get::<f64>(&p, "Percentage").unwrap_or(0.0) as f32,
        state,
        time_left: secs.filter(|s| *s > 0).map(|s| Duration::from_secs(s as u64)),
    })
}

/// UPower `Type` enum → short label. Returns `None` for things that aren't
/// peripherals (line power, the laptop's own battery, UPS, …).
pub fn peripheral_kind(t: u32) -> Option<&'static str> {
    Some(match t {
        5 => "mouse",
        6 => "keyboard",
        8 => "phone",
        9 => "media player",
        10 => "tablet",
        12 => "gamepad",
        13 => "pen",
        14 => "touchpad",
        17 => "headset",
        18 => "speakers",
        19 => "headphones",
        21 => "audio",
        22 => "remote",
        26 => "wearable",
        28 => "bluetooth",
        _ => return None,
    })
}

pub fn read_peripherals(system: &Connection) -> Vec<Peripheral> {
    let paths: Vec<OwnedObjectPath> = match system
        .call_method(Some(UPOWER), "/org/freedesktop/UPower", Some(UPOWER), "EnumerateDevices", &())
        .and_then(|m| m.body().deserialize())
    {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    paths
        .iter()
        .filter_map(|path| {
            let p = all_props(system, UPOWER, path.as_str(), UPOWER_DEV).ok()?;
            if get::<bool>(&p, "PowerSupply").unwrap_or(false) {
                return None;
            }
            let kind = peripheral_kind(get::<u32>(&p, "Type")?)?;
            let name =
                get::<String>(&p, "Model").filter(|m| !m.is_empty()).unwrap_or_else(|| kind.to_string());
            let percent = get::<f64>(&p, "Percentage").map(|v| v as f32).filter(|v| *v > 0.0);
            Some(Peripheral { name, kind, percent })
        })
        .collect()
}

// ------------------------------------------------------------ NetworkManager

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";

pub fn read_wifi(system: &Connection) -> Avail<Wifi> {
    read_wifi_inner(system).map_err(|e| unavailable(e, "NetworkManager not running"))
}

fn read_wifi_inner(c: &Connection) -> Result<Wifi> {
    let p = all_props(c, NM, NM_PATH, NM)?;
    let devices: Vec<OwnedObjectPath> = get(&p, "Devices").unwrap_or_default();
    let mut wifi_dev = None;
    for d in &devices {
        // NM_DEVICE_TYPE_WIFI = 2
        if prop::<u32>(c, NM, d.as_str(), "org.freedesktop.NetworkManager.Device", "DeviceType").ok()
            == Some(2)
        {
            wifi_dev = Some(d.clone());
            break;
        }
    }
    let perms: HashMap<String, String> = c
        .call_method(Some(NM), NM_PATH, Some(NM), "GetPermissions", &())
        .and_then(|m| m.body().deserialize())
        .unwrap_or_default();
    let toggle = perms
        .get("org.freedesktop.NetworkManager.enable-disable-wifi")
        .map(|s| Permission::parse(s))
        .unwrap_or(Permission::Yes);

    let mut w = Wifi {
        has_adapter: wifi_dev.is_some(),
        enabled: get(&p, "WirelessEnabled").unwrap_or(false),
        hardware_enabled: get(&p, "WirelessHardwareEnabled").unwrap_or(true),
        toggle,
        connection: None,
        connection_type: None,
        strength: None,
    };
    if let Some(primary) = get::<OwnedObjectPath>(&p, "PrimaryConnection").filter(|o| o.as_str() != "/")
        && let Ok(a) = all_props(c, NM, primary.as_str(), "org.freedesktop.NetworkManager.Connection.Active")
    {
        w.connection = get(&a, "Id");
        w.connection_type = get::<String>(&a, "Type").map(|t| match t.as_str() {
            "802-11-wireless" => "wifi".to_string(),
            "802-3-ethernet" => "ethernet".to_string(),
            other => other.to_string(),
        });
    }
    if w.connection_type.as_deref() == Some("wifi")
        && let Some(dev) = &wifi_dev
    {
        let ap: Option<OwnedObjectPath> =
            prop(c, NM, dev.as_str(), "org.freedesktop.NetworkManager.Device.Wireless", "ActiveAccessPoint")
                .ok();
        if let Some(ap) = ap.filter(|o| o.as_str() != "/") {
            w.strength =
                prop(c, NM, ap.as_str(), "org.freedesktop.NetworkManager.AccessPoint", "Strength").ok();
        }
    }
    Ok(w)
}

pub fn set_wifi(system: &Connection, on: bool) -> Result<()> {
    set_prop(system, NM, NM_PATH, NM, "WirelessEnabled", on)
}

// -------------------------------------------------------------------- BlueZ

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub fn read_bluetooth(system: &Connection) -> Avail<Bluetooth> {
    let objs: ManagedObjects = system
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .and_then(|m| m.body().deserialize())
        .map_err(|e| unavailable(e.into(), "Bluetooth service not running"))?;
    parse_bluez(&objs).ok_or_else(|| "No Bluetooth adapter".into())
}

fn parse_bluez(objs: &ManagedObjects) -> Option<Bluetooth> {
    let mut adapters: Vec<_> =
        objs.iter().filter_map(|(path, ifs)| Some((path, ifs.get("org.bluez.Adapter1")?))).collect();
    adapters.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    let (adapter_path, adapter) = adapters.first()?;
    let mut devices: Vec<BtDevice> = objs
        .iter()
        .filter(|(path, _)| path.as_str().starts_with(adapter_path.as_str()))
        .filter_map(|(_, ifs)| {
            let d = ifs.get("org.bluez.Device1")?;
            // Only paired or connected devices; scanning results are noise.
            let connected = get::<bool>(d, "Connected").unwrap_or(false);
            if !connected && !get::<bool>(d, "Paired").unwrap_or(false) {
                return None;
            }
            Some(BtDevice {
                name: get::<String>(d, "Alias")
                    .or_else(|| get(d, "Name"))
                    .unwrap_or_else(|| "Unknown".into()),
                icon: get(d, "Icon").unwrap_or_default(),
                connected,
                battery: ifs.get("org.bluez.Battery1").and_then(|b| get::<u8>(b, "Percentage")),
            })
        })
        .collect();
    devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
    Some(Bluetooth {
        adapter_path: adapter_path.to_string(),
        powered: get(adapter, "Powered").unwrap_or(false),
        devices,
    })
}

pub fn set_bluetooth(system: &Connection, adapter_path: &str, on: bool) -> Result<()> {
    set_prop(system, "org.bluez", adapter_path, "org.bluez.Adapter1", "Powered", on)
}

// ----------------------------------------------------------- power profiles

/// (bus name, path, interface): the new UPower name first, then the legacy
/// one (still provided by power-profiles-daemon and tuned-ppd).
const PPD: [(&str, &str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.UPower.PowerProfiles",
    ),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles"),
];

pub fn read_power_profiles(system: &Connection) -> Avail<PowerProfiles> {
    let mut last = None;
    for (dest, path, iface) in PPD {
        match all_props(system, dest, path, iface) {
            Ok(p) => {
                let list: Vec<HashMap<String, OwnedValue>> = get(&p, "Profiles").unwrap_or_default();
                let mut available: Vec<String> =
                    list.iter().filter_map(|m| get::<String>(m, "Profile")).collect();
                available.sort_by_key(|p| profile_order(p));
                return Ok(PowerProfiles { active: get(&p, "ActiveProfile").unwrap_or_default(), available });
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.map(|e| unavailable(e, "No power-profiles service")).unwrap_or_default())
}

fn profile_order(p: &str) -> u8 {
    match p {
        "power-saver" => 0,
        "balanced" => 1,
        "performance" => 2,
        _ => 3,
    }
}

pub fn set_power_profile(system: &Connection, profile: &str) -> Result<()> {
    let mut last = None;
    for (dest, path, iface) in PPD {
        match set_prop(system, dest, path, iface, "ActiveProfile", profile) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap())
}

// ------------------------------------------------------------ power actions

const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MGR: &str = "org.freedesktop.login1.Manager";

pub fn read_power_caps(system: &Connection) -> PowerCaps {
    let can = |m: &str| -> Option<Permission> {
        let s: String = system
            .call_method(Some(LOGIND), LOGIND_PATH, Some(LOGIND_MGR), m, &())
            .ok()?
            .body()
            .deserialize()
            .ok()?;
        Some(Permission::parse(&s))
    };
    PowerCaps {
        suspend: can("CanSuspend"),
        hibernate: can("CanHibernate"),
        reboot: can("CanReboot"),
        power_off: can("CanPowerOff"),
    }
}

/// Runs a power action. Logout/reboot/shutdown go through KDE's session
/// manager first so open apps get to save; logind is the fallback. All logind
/// calls pass `interactive = true`, so if polkit wants a password it shows its
/// own dialog: we never escalate silently.
pub fn power(session: Option<&Connection>, system: Option<&Connection>, a: PowerAction) -> Result<()> {
    let kde = |method: &str| -> Result<()> {
        let c = session.context("no session bus")?;
        c.call_method(Some("org.kde.Shutdown"), "/Shutdown", Some("org.kde.Shutdown"), method, &())?;
        Ok(())
    };
    let sys = system.context("no system bus");
    let logind = |method: &str| -> Result<()> {
        sys.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?.call_method(
            Some(LOGIND),
            LOGIND_PATH,
            Some(LOGIND_MGR),
            method,
            &(true,),
        )?;
        Ok(())
    };
    let session_call = |method: &str| -> Result<()> {
        sys.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?.call_method(
            Some(LOGIND),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            method,
            &(),
        )?;
        Ok(())
    };
    match a {
        PowerAction::Lock => session_call("Lock"),
        PowerAction::Suspend => logind("Suspend"),
        PowerAction::Hibernate => logind("Hibernate"),
        PowerAction::Logout => kde("logout").or_else(|_| session_call("Terminate")),
        PowerAction::Reboot => kde("logoutAndReboot").or_else(|_| logind("Reboot")),
        PowerAction::PowerOff => kde("logoutAndShutdown").or_else(|_| logind("PowerOff")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn ov<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
        v.into().try_to_owned().unwrap()
    }

    #[test]
    fn sysfs_backlight() {
        let dir = std::env::temp_dir().join(format!("vantage-bl-{}", std::process::id()));
        let bl = dir.join("intel_backlight");
        std::fs::create_dir_all(&bl).unwrap();
        std::fs::write(bl.join("brightness"), "300\n").unwrap();
        std::fs::write(bl.join("max_brightness"), "1200\n").unwrap();
        // A broken entry (max 0) is skipped.
        let bad = dir.join("acpi_video0");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("brightness"), "0").unwrap();
        std::fs::write(bad.join("max_brightness"), "0").unwrap();
        let d = read_sysfs_backlights(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].id, "sys:intel_backlight");
        assert!((d[0].fraction() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn bluez_objects() {
        let mut objs: ManagedObjects = HashMap::new();
        let path = |s: &str| OwnedObjectPath::try_from(s).unwrap();
        objs.insert(
            path("/org/bluez/hci0"),
            HashMap::from([("org.bluez.Adapter1".into(), HashMap::from([("Powered".into(), ov(true))]))]),
        );
        objs.insert(
            path("/org/bluez/hci0/dev_AA"),
            HashMap::from([
                (
                    "org.bluez.Device1".into(),
                    HashMap::from([
                        ("Alias".into(), ov("WH-1000XM4")),
                        ("Connected".into(), ov(true)),
                        ("Icon".into(), ov("audio-headset")),
                    ]),
                ),
                ("org.bluez.Battery1".into(), HashMap::from([("Percentage".into(), ov(80u8))])),
            ]),
        );
        objs.insert(
            path("/org/bluez/hci0/dev_BB"),
            HashMap::from([(
                "org.bluez.Device1".into(),
                HashMap::from([("Alias".into(), ov("Stranger's TV"))]),
            )]),
        );
        let bt = parse_bluez(&objs).unwrap();
        assert!(bt.powered);
        assert_eq!(bt.adapter_path, "/org/bluez/hci0");
        assert_eq!(bt.devices.len(), 1, "unpaired, unconnected devices are hidden");
        assert_eq!(bt.devices[0].battery, Some(80));
    }

    #[test]
    fn peripheral_kinds() {
        assert_eq!(peripheral_kind(5), Some("mouse"));
        assert_eq!(peripheral_kind(1), None); // line power
        assert_eq!(peripheral_kind(2), None); // laptop battery
    }
}
