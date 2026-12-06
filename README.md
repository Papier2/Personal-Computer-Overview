# Vantage

A lightweight desktop command center for **Nobara Linux / KDE Plasma** that
combines a system monitor (btop-style), an audio visualizer (CAVA-style) and a
local music player (Hummingbird-style) in one polished, space-efficient window,
with a separate borderless mini-player. Written in Rust on
[GPUI](https://crates.io/crates/gpui) (the GPU-accelerated UI framework behind
the Zed editor). Runs entirely as a normal user: no root, no sudo.

> Working name. Status: **Phase 1 (core app) + Phase 2 (system monitoring)**.
> The player and visualizer panels are wired but show "arrives in Phase N"
> until those workstreams land.

## Build & run on Nobara (KDE Plasma)

1. Rust toolchain (user-level):
   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```
2. Build dependencies (one-time; these are dev headers, the app itself never needs root):
   ```sh
   sudo dnf install gcc clang pkgconf-pkg-config libxkbcommon-devel libxkbcommon-x11-devel \
     wayland-devel vulkan-loader-devel libxcb-devel fontconfig-devel freetype-devel \
     openssl-devel alsa-lib-devel pipewire-devel dbus-devel
   ```
3. Run:
   ```sh
   cargo run --release
   ```
   The first build compiles GPUI and takes several minutes; later builds are fast.
4. Install for your user (adds it to the KDE app menu):
   ```sh
   ./install.sh
   ```

Needs a Vulkan driver (Mesa RADV/ANV, or NVIDIA's driver), which Nobara ships by
default. Works on Wayland and X11.

## Using it

* **Toolbar (top right):** ⠿ edit layout · ↕ compact/comfortable density ·
  ⚙ dark/light theme · ⤡ switch to mini-player.
* **Edit mode (⠿):** drag a card by its title to move it, ↔ / ↕ to cycle its
  width / height, ✕ to hide, **+** to add hidden panels, ▦ to switch presets.
* **Narrow windows reflow** to fewer columns automatically.
* **Graphs:** hover for the exact value.
* **Mini-player:** borderless card, drag it anywhere. Double-click it (or
  hover → ⤢) to go back to the dashboard. `vantage --dashboard` always starts
  in the dashboard. To keep it above other windows on KDE Wayland, right-click its
  taskbar entry → More → Keep Above Others (or add a KWin window rule for
  window class `vantage-mini`).

Settings are saved to `~/.config/vantage/config.toml` (override with
`VANTAGE_CONFIG=/path/config.toml`). A broken config is moved aside to
`config.toml.bad` and defaults are used.

## What works without root

| Feature | Source | Notes |
|---|---|---|
| CPU total/per-core, frequency, load | `/proc`, `/sys` via `sysinfo` | |
| CPU / GPU temperature | hwmon (`k10temp`, `coretemp`, `amdgpu`…) | Hidden if the driver exposes no sensor |
| RAM / swap | `/proc/meminfo` | |
| GPU utilisation & VRAM | amdgpu sysfs, NVIDIA NVML (runtime-loaded), Vulkan | Intel iGPU busy % needs perf privileges → shown as unavailable |
| Disks space + I/O rate | `/proc`, `statvfs` | btrfs subvolumes are merged per device |
| Network rates & totals | `/proc/net/dev` | loopback excluded |
| Processes (CPU %, memory) | `/proc` | Kill/renice: planned, own processes only |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design and module boundaries.
