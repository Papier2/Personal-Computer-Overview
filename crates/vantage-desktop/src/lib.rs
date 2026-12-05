//! Desktop controls & KDE integration. Owned by the Linux/KDE Integration
//! workstream.
//!
//! SKELETON STATUS: empty. Planned (all user-level, no root):
//! * Volume / output device via PipeWire (or `wpctl`-free D-Bus where possible)
//! * Brightness via `org.kde.Solid.PowerManagement` (D-Bus)
//! * Battery via UPower, Wi-Fi via NetworkManager, Bluetooth via BlueZ (D-Bus)
//! * MPRIS server so KDE media controls drive `vantage-player`
//! * Power profiles via `net.hadess.PowerProfiles`
//!
//! Register panels with ids under `desktop.*`.

use gpui::App;

pub fn init(_cx: &mut App) {}
