# CPU / GPU control: research and implementation plan

_Researched 2026-12-06 for Nobara (Fedora-based) + KDE Plasma 6, normal user, no silent privilege use. Items marked **unverified** need checking on a real Nobara box._

## Summary

| Feature | API | Normal user? | Tier |
|---|---|---|---|
| Power profile (saver / balanced / performance) | `org.freedesktop.UPower.PowerProfiles` (tuned-ppd) | Yes | 1 (done in vantage-desktop) |
| Full tuned profile (e.g. `latency-performance`) | `com.redhat.tuned` `switch_profile` | Yes (polkit `allow_active=yes`) | 1 |
| Nice (raise only) / CPU affinity / ioprio of own processes | syscalls | Yes | 1 (renice exists in `procctl.rs`) |
| GameMode list / force for a game PID | `com.feralinteractive.GameMode` (session bus) | Yes | 1 |
| MangoHud FPS | its CSV log | Yes (read-only) | 1 |
| Governor, EPP, boost, min/max freq, amd-pstate mode, SMT | `/sys/devices/system/cpu/...` | No (root-only writes) | tuned profiles, or optional own helper (3) |
| GPU perf level, power cap, fan curve, OC/UV (AMD/NVIDIA/Intel) | amdgpu sysfs / NVML / i915-xe sysfs | No | 2 via **LACT** daemon |
| Case / motherboard fans | hwmon `pwmN`, CoolerControl | No / via daemon | 2 via **CoolerControl** |

## Key findings

- **CPU.** Fedora 41+ ships **tuned + tuned-ppd** (Nobara probably the same, **unverified**). tuned's D-Bus API (`com.redhat.tuned`, `/Tuned`) lets any active-session user `switch_profile` without a password: the cleanest no-root "gaming / latency / powersave" CPU tuning. All raw cpufreq/EPP/boost/SMT sysfs files are root-writable only. Read `energy_performance_available_preferences` rather than hard-coding EPP values (amd-pstate keeps changing, e.g. per-CPU dynamic EPP in Linux 7.3).
- **AMD GPU.** `power_dpm_force_performance_level`, `pp_power_profile_mode`, `power1_cap`, `gpu_od/fan_ctrl/*`, `pp_od_clk_voltage` (OC/UV needs the `amdgpu.ppfeaturemask` kernel flag): all root.
- **LACT** (`lactd`, Rust, root daemon) is the right backend: Unix socket `/run/lactd.sock`, newline-delimited JSON. Access is by group from `/etc/lact/config.yaml` (typically `wheel`, which a Nobara desktop user is in). Changes go `set_gpu_config` → `confirm_pending_config` and **auto-revert after 5 s if not confirmed**. Covers AMD, NVIDIA (via NVML, works on Wayland) and some Intel. Fedora COPR `ilyaz/LACT`; in Nobara's repos per user reports (**unverified**). CoreCtrl uses a private helper protocol: only offer "open CoreCtrl".
- **NVIDIA.** NVML *set* calls (power limit, locked clocks, fan policy) need root; nvidia-settings offsets/fans need X11 (not Plasma Wayland). Use LACT.
- **Fans.** Raw hwmon is root-only and fights fancontrol/BIOS. **CoolerControl** daemon has a localhost REST API; v4+ requires an access token (older versions had an unauthenticated API, CVE-2026-5300). Vantage would store a user-pasted token in the keyring. Endpoints **unverified**: pin to the installed version's OpenAPI.
- **GameMode.** All D-Bus methods are unprivileged: `ListGames`, `RegisterGameByPIDFd`, `QueryStatusByPID`, signals on register/unregister. Lets Vantage show which game is boosted and "force GameMode" for the detected Steam game.

## Safety guardrails (all tiers)

- 🔒 badge + "needs administrator / handled by LACT" label on every privileged control; never pkexec/sudo silently.
- OC/UV and fan curves behind an explicit confirm, showing device min/max.
- Apply → "Keep these settings? Reverting in 15 s" (maps to LACT's `confirm_pending_config`).
- Nothing persists by default; "apply at boot" opt-in, skipped after a crash.
- Show live clock/temp/power right after each change. Refuse offlining CPU0.

## Plan

**Tier 1: plain user (~1 week).** New crate `crates/vantage-control` (depends only on vantage-core/ui; own thread + flume channel like `vantage-sysmon/src/store.rs`):
- tuned profile picker (`profiles2`, `active_profile`, `switch_profile`).
- GameMode games list + "Force GameMode".
- Process affinity / ioprio (extend sysmon's process menu; e.g. pin a game to the V-Cache CCD on X3D CPUs).
- Read-only CPU/GPU tuning state (governor, EPP, pstate mode, boost, GPU perf level, power cap) so locked controls show real values.
- MangoHud CSV reader for last-session FPS.

**Tier 2: existing daemons (~2–3 weeks).** Detect each, show "not installed / no access / connected", and explain how to fix (never fix permissions ourselves):
- LACT client (serde_json over the socket): perf level, power profile mode, power cap slider, fan-curve editor, OC/UV section collapsed behind a warning. One backend for AMD + NVIDIA.
- CoolerControl: mode/profile selection first, token in Secret Service.

**Tier 3: own privileged helper (~3–4 weeks + security review), deferred.** Only CPU knobs LACT/tuned don't cover (EPP, boost, max-freq cap, amd-pstate mode, SMT). Separate `vantage-helperd` on the system bus (`org.vantage.Control1`), typed/clamped methods only (never paths), polkit action `auth_admin_keep`, auto-revert unless confirmed, revert when the caller disconnects, no persistence. Needs a one-time root install (separate optional RPM), which conflicts with the no-sudo install, so it's optional.

**Panels:** `control.cpu` (profile pills, tuned dropdown, locked EPP/governor/boost rows), `control.gpu` (per card, "via LACT · connected" header), `control.fans` (CoolerControl), plus GameMode/MangoHud in the existing gaming panel.

## Recommendation

Build Tier 1 now, then Tier 2 with LACT first (it gives real GPU control on both AMD and NVIDIA without us shipping anything privileged). Skip Tier 3 unless tuned profiles turn out to be too coarse.
