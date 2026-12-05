# Desktop controls, KDE integration, gaming & packaging

Owner: **Linux & KDE Integration** workstream (`crates/vantage-desktop`,
`packaging/`, `install.sh`).

## Panels

| Id | Default span | Shows |
|---|---|---|
| `desktop.controls` | 2×2 | Volume slider + mute, output-device pills, brightness per display, Wi-Fi / Bluetooth toggles, battery, power-profile switch |
| `desktop.devices` | 1×1 | Paired/connected Bluetooth devices and UPower peripherals (mouse, headset, gamepad…) with battery % |
| `desktop.power` | 1×1 | Lock, Sleep, Hibernate, Log out, Restart, Shut down |
| `desktop.gaming` | 1×2 | Running Steam game, GameMode state, installed games by last played with ▶ launch |

Sliders: click anywhere on the bar (20 steps) or scroll for ±2 %.
Session-ending actions (log out, restart, shut down) need a second click within 4 s.

## How each control works, and what it needs

Nothing calls `sudo` or `pkexec`. Where polkit guards an action, we *ask the
service first* and label the control; the call is made with
`interactive = true`, so if a password is required polkit shows its own KDE
dialog. We never see credentials.

| Feature | Interface | Privileges on a default Nobara/Fedora KDE install |
|---|---|---|
| Volume, mute, output device | `pactl` (pipewire-pulseaudio); `wpctl` fallback | user |
| Instant volume updates | `pactl subscribe` | user |
| Brightness (laptop + DDC/CI monitors) | `org.kde.ScreenBrightness` (Plasma ≥ 6.2, session bus) | user |
| Brightness fallback | logind `Session.SetBrightness` + `/sys/class/backlight` | user (active session) |
| Battery | UPower `DisplayDevice` | user |
| Peripheral batteries | UPower `EnumerateDevices`, BlueZ `Battery1` | user |
| Wi-Fi on/off, connection, signal | NetworkManager | polkit `enable-disable-wifi`: shown as 🔒 when NM reports `auth` |
| Bluetooth on/off, devices | BlueZ `Adapter1.Powered` | user; rfkill hard-block is reported, not bypassed |
| Power profiles | `org.freedesktop.UPower.PowerProfiles`, fallback `net.hadess.PowerProfiles` (power-profiles-daemon or tuned-ppd) | user (active session) |
| Lock | logind `Session.Lock` | user |
| Sleep / Hibernate | logind `Suspend` / `Hibernate` | shown as "needs password" / "unavailable" from `CanSuspend` etc. |
| Log out / Restart / Shut down | `org.kde.Shutdown` (saves the session), fallback logind | as above |
| KDE media controls → our player | MPRIS server `org.mpris.MediaPlayer2.vantage` | user |

Why `pactl` and not a library: PipeWire has no D-Bus control API, and linking
libpulse just for this would add C build deps to every build. The tools return
in milliseconds and only run on the desktop thread. If `pactl` is missing
(package `pulseaudio-utils`), volume still works through `wpctl`, but output
switching is hidden.

### Resource use

One background thread (`vantage-desktop`) owns both D-Bus connections. It polls
every 3 s **only while a desktop panel is on screen**, and sends the UI an
update only when something changed. Volume changes from keys/applets arrive
instantly through a `pactl subscribe` child process. The MPRIS thread only
claims its bus name once something has played, so KDE doesn't show an empty
"Vantage" player.

## Game integration (research → what's implemented)

* **Steam library** (implemented): `libraryfolders.vdf` + `appmanifest_*.acf`
  in `~/.local/share/Steam`, `~/.steam/steam` and Flatpak
  (`~/.var/app/com.valvesoftware.Steam/…`). Proton/runtime "apps" are filtered.
  Rescanned at most once a minute, or right after a game starts.
* **Running game** (implemented): Steam launches every game through its
  `reaper` helper with `SteamLaunch AppId=<id>` in the command line, so a scan
  of `/proc/*/cmdline` finds it with no Steam API and no privileges. Works for
  Proton and native games.
* **GameMode** (implemented): `com.feralinteractive.GameMode.ClientCount` on the
  session bus (Nobara ships gamemode).
* **Launching** (implemented): `xdg-open steam://rungameid/<id>`, which works
  for native and Flatpak Steam.
* **Ideas for later**: Lutris (`~/.local/share/lutris/pga.db`, SQLite) and
  Heroic (`~/.config/heroic/…json`) libraries; a "gaming" layout preset that
  the app switches to when a game starts (needs the lead/UI to expose preset
  switching; `DesktopHandle` already gives other modules the running game);
  MangoHud FPS isn't readable from outside the game process without its
  logging, so frame-time graphs would need MangoHud's CSV log.

## Packaging & install (no sudo)

| Option | Verdict |
|---|---|
| `./install.sh` → `~/.local` | **Supported path.** Binary in `~/.local/bin`, menu entry + icon in `~/.local/share`, optional `--autostart`, `--uninstall`. Refuses to run as root. |
| RPM (`packaging/vantage.spec`) | Ready for a future COPR. Building works as a user; *installing* any RPM needs root, so it's optional. |
| Flatpak | **Not recommended.** The sandbox has its own PID namespace (no host process list), needs `--system-talk-name` for every service above, filesystem holes for Steam and `/sys`, and GPUI needs the Vulkan runtime extension. Most of the app's value would be sandboxed away. |
| AppImage | Possible later for sharing a single file; no advantage on the author's own machine. |

Building from source still needs the one-time `dnf install` of dev headers
listed in the README; the app itself never needs root.

## Requests for other workstreams / the lead

* `vantage-ui`: icons for Wi-Fi, Bluetooth, brightness, power and gamepad
  (brightness now uses `Icon::Sun`; the rest use text until then), and a shared slider widget (ours is local in
  `panels.rs`: 20 click zones + scroll, could move to `widgets`).
* Default layouts don't include `desktop.*` panels yet; add them from **+** in
  edit mode, or the lead can put `desktop.controls` into a preset.

## Testing

* Unit tests: pactl/wpctl parsing, VDF/manifest parsing, Steam library scan
  (temp dir with symlinked roots), `/proc` cmdline parsing, BlueZ object
  parsing, sysfs backlight reading, MPRIS diffing/seek/repeat maths.
* Live D-Bus tests (`tests/`): an MPRIS round trip (properties + method calls
  → `PlayerCommand`s) and mock UPower / power-profiles / NetworkManager
  services. They skip without a session bus; run them with
  `dbus-run-session -- cargo test -p vantage-desktop`.
* Not verifiable in CI (needs a real Plasma session): KDE brightness, BlueZ,
  logind actions, the panels' look. Please report anything odd on Nobara.
