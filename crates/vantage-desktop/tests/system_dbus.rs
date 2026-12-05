//! Reads mock UPower / power-profiles / NetworkManager services served on a
//! private session bus, to check our property decoding against the real wire
//! types. Skipped when no session bus is available; run locally with
//! `dbus-run-session cargo test -p vantage-desktop`.

use std::collections::HashMap;

use vantage_desktop::model::{ChargeState, Permission};
use vantage_desktop::system;
use zbus::blocking::{Connection, connection};
use zbus::interface;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

struct Display;
#[interface(name = "org.freedesktop.UPower.Device")]
impl Display {
    #[zbus(property)]
    fn is_present(&self) -> bool {
        true
    }
    #[zbus(property, name = "Type")]
    fn kind(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn percentage(&self) -> f64 {
        84.0
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn time_to_empty(&self) -> i64 {
        4800
    }
    #[zbus(property)]
    fn time_to_full(&self) -> i64 {
        0
    }
}

struct Ppd {
    active: String,
}
#[interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl Ppd {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.active.clone()
    }
    #[zbus(property)]
    fn set_active_profile(&mut self, p: String) {
        self.active = p;
    }
    #[zbus(property)]
    fn profiles(&self) -> Vec<HashMap<String, OwnedValue>> {
        ["performance", "balanced", "power-saver"]
            .iter()
            .map(|p| HashMap::from([("Profile".to_string(), Value::from(*p).try_to_owned().unwrap())]))
            .collect()
    }
}

struct Nm;
#[interface(name = "org.freedesktop.NetworkManager")]
impl Nm {
    fn get_permissions(&self) -> HashMap<String, String> {
        HashMap::from([("org.freedesktop.NetworkManager.enable-disable-wifi".into(), "auth".into())])
    }
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn wireless_hardware_enabled(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn devices(&self) -> Vec<OwnedObjectPath> {
        vec![]
    }
    #[zbus(property)]
    fn primary_connection(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/").unwrap()
    }
}

fn serve(
    name: &str,
    f: impl FnOnce(connection::Builder<'static>) -> zbus::Result<connection::Builder<'static>>,
) -> Option<Connection> {
    let b = connection::Builder::session().ok()?;
    f(b).ok()?.name(name.to_string()).ok()?.build().ok()
}

#[test]
fn reads_mock_services() {
    let Ok(client) = Connection::session() else {
        eprintln!("no session bus; skipping");
        return;
    };
    let _upower = serve("org.freedesktop.UPower", |b| {
        b.serve_at("/org/freedesktop/UPower/devices/DisplayDevice", Display)
    })
    .expect("serve upower");
    let _ppd = serve("org.freedesktop.UPower.PowerProfiles", |b| {
        b.serve_at("/org/freedesktop/UPower/PowerProfiles", Ppd { active: "balanced".into() })
    })
    .expect("serve ppd");
    let _nm = serve("org.freedesktop.NetworkManager", |b| b.serve_at("/org/freedesktop/NetworkManager", Nm))
        .expect("serve nm");

    let bat = system::read_battery(&client).unwrap();
    assert_eq!(bat.percent, 84.0);
    assert_eq!(bat.state, ChargeState::Discharging);
    assert_eq!(bat.time_left.unwrap().as_secs(), 4800);

    let pp = system::read_power_profiles(&client).unwrap();
    assert_eq!(pp.active, "balanced");
    assert_eq!(pp.available, ["power-saver", "balanced", "performance"]);
    system::set_power_profile(&client, "performance").unwrap();
    assert_eq!(system::read_power_profiles(&client).unwrap().active, "performance");

    let w = system::read_wifi(&client).unwrap();
    assert!(w.enabled && !w.has_adapter);
    assert_eq!(w.toggle, Permission::NeedsAuth);

    // Missing services give a friendly reason, not a D-Bus error dump.
    assert_eq!(system::read_bluetooth(&client).unwrap_err(), "Bluetooth service not running");
}
