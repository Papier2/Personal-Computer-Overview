//! Thin helpers over blocking `zbus` so the readers in [`crate::system`] stay
//! short. Every call has a timeout-free fast path: D-Bus calls to local
//! services answer in well under a millisecond, and they only ever run on the
//! desktop service thread.

use std::collections::HashMap;

use anyhow::{Context as _, Result};
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedValue, Value};

pub const PROPS: &str = "org.freedesktop.DBus.Properties";

/// Reads one property.
pub fn prop<T>(conn: &Connection, dest: &str, path: &str, iface: &str, name: &str) -> Result<T>
where
    T: TryFrom<OwnedValue>,
    <T as TryFrom<OwnedValue>>::Error: std::fmt::Display,
{
    let reply = conn
        .call_method(Some(dest), path, Some(PROPS), "Get", &(iface, name))
        .with_context(|| format!("{dest} {path} {iface}.{name}"))?;
    let v: OwnedValue = reply.body().deserialize()?;
    T::try_from(v).map_err(|e| anyhow::anyhow!("{iface}.{name}: {e}"))
}

/// Reads all properties of an interface.
pub fn all_props(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
) -> Result<HashMap<String, OwnedValue>> {
    let reply = conn.call_method(Some(dest), path, Some(PROPS), "GetAll", &(iface,))?;
    Ok(reply.body().deserialize()?)
}

/// Writes one property.
pub fn set_prop<'a>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
    value: impl Into<Value<'a>>,
) -> Result<()> {
    conn.call_method(Some(dest), path, Some(PROPS), "Set", &(iface, name, value.into()))
        .with_context(|| format!("setting {iface}.{name}"))?;
    Ok(())
}

/// Typed lookup in a property map (`GetAll`, `GetManagedObjects`).
pub fn get<T>(map: &HashMap<String, OwnedValue>, key: &str) -> Option<T>
where
    T: TryFrom<OwnedValue>,
{
    T::try_from(map.get(key)?.try_clone().ok()?).ok()
}

/// True if the error means "nobody owns that bus name", i.e. the service
/// isn't installed or running, as opposed to a real failure.
pub fn is_missing_service(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        let s = c.to_string();
        s.contains("ServiceUnknown")
            || s.contains("was not provided by any .service files")
            || s.contains("UnknownObject")
    })
}

/// Friendlier text for errors shown in the UI.
pub fn short_error(e: &anyhow::Error) -> String {
    let s = format!("{e:#}");
    if s.contains("NotAuthorized") || s.contains("AccessDenied") || s.contains("PermissionDenied") {
        return "Not allowed for this user (polkit denied)".into();
    }
    if s.contains("org.bluez.Error.Blocked") || s.contains("rfkill") {
        return "Blocked by a hardware/rfkill switch".into();
    }
    s.lines().next().unwrap_or("").chars().take(120).collect()
}
