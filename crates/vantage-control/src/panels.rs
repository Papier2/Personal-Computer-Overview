//! Panels: `control.cpu` (tuned profiles + locked CPU knobs),
//! `control.gpu` (LACT: power cap, performance level, fans) and
//! `control.gaming` (GameMode, core pinning, MangoHud FPS).

use std::time::{Instant, SystemTime};

use gpui::{
    App, AppContext as _, Context, ElementId, Entity, FontWeight, IntoElement, ParentElement, Render,
    SharedString, Stateful, Styled, Window, div, prelude::*, px,
};
use vantage_ui::widgets::{chip, kv, section, segmented, tooltip, unavailable};
use vantage_ui::{ActiveTheme, Icon, PanelDescriptor, PanelRegistry};

use crate::affinity;
use crate::lact::{Edit, FanPreset, LactStatus};
use crate::service::{Action, ControlStore};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Cpu,
    Gpu,
    Gaming,
    /// Only the things you can change: tuned profile + LACT GPU controls.
    Tuning,
}

pub fn register(store: Entity<ControlStore>, cx: &mut App) {
    for (id, title, icon, span, kind) in [
        ("control.cpu", "CPU tuning", Icon::Cpu, (1, 2), Kind::Cpu),
        ("control.gpu", "GPU tuning", Icon::Gpu, (1, 2), Kind::Gpu),
        ("control.gaming", "Game boost", Icon::Play, (1, 2), Kind::Gaming),
        ("control.tuning", "Tuning", Icon::Gpu, (2, 2), Kind::Tuning),
    ] {
        let store = store.clone();
        PanelRegistry::register(
            cx,
            PanelDescriptor::new(id, title, icon, span, move |_, cx| {
                let store = store.clone();
                cx.new(|cx| ControlPanel::new(store, kind, cx)).into()
            }),
        );
    }
}

pub struct ControlPanel {
    store: Entity<ControlStore>,
    kind: Kind,
    show_all_profiles: bool,
}

impl ControlPanel {
    fn new(store: Entity<ControlStore>, kind: Kind, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store, kind, show_all_profiles: false }
    }
}

/// Small text button.
fn btn(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    primary: bool,
    cx: &App,
) -> Stateful<gpui::Div> {
    let t = cx.theme();
    let m = t.metrics();
    div()
        .id(id)
        .flex_none()
        .px(px(8.))
        .py(px(3.))
        .rounded(m.radius_small)
        .text_size(m.text_sm)
        .cursor_pointer()
        .when(primary, |d| d.bg(t.accent).text_color(t.background))
        .when(!primary, |d| d.bg(t.surface_hover).text_color(t.text).hover(|s| s.bg(t.border_strong)))
        .child(text.into())
}

/// Read-only value with a lock: changing it needs root.
fn locked(key: &str, value: Option<String>, cx: &App) -> Option<gpui::AnyElement> {
    let v = value?;
    Some(
        div()
            .id(SharedString::from(format!("lock-{key}")))
            .tooltip(tooltip("Needs root to change. Use a tuned profile above instead."))
            .child(kv(format!("🔒 {key}"), v, cx))
            .into_any_element(),
    )
}

fn hint(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let t = cx.theme();
    div().text_size(t.metrics().text_xs).text_color(t.text_faint).child(text.into())
}

impl Render for ControlPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.kind {
            Kind::Cpu => self.cpu(false, cx),
            Kind::Gpu => self.gpu(false, cx),
            Kind::Gaming => self.gaming(cx),
            Kind::Tuning => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(self.cpu(true, cx))
                .child(self.gpu(true, cx))
                .into_any_element(),
        };
        let t = cx.theme().clone();
        let msg = self.store.read(cx).state.message.clone();
        div()
            .id("control-scroll")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(body)
            .when_some(msg, |d, (text, err)| {
                d.child(
                    div()
                        .pt(px(4.))
                        .text_size(t.metrics().text_xs)
                        .text_color(if err { t.bad } else { t.good })
                        .child(text),
                )
            })
    }
}

impl ControlPanel {
    fn cpu(&mut self, controls_only: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = cx.theme().clone();
        let st = self.store.read(cx).state.clone();
        let mut col = div().flex().flex_col().gap(px(3.));
        match &st.tuned {
            Some(tuned) => {
                col = col.child(section("POWER / PERFORMANCE PROFILE (tuned)", cx));
                let mut profiles: Vec<&(String, String)> = tuned
                    .profiles
                    .iter()
                    .filter(|(n, _)| {
                        self.show_all_profiles || crate::tuned::is_common(n) || *n == tuned.active
                    })
                    .collect();
                profiles.sort_by_key(|(n, _)| (!crate::tuned::is_common(n), n.clone()));
                let mut pills = div().flex().flex_wrap().gap(px(4.));
                for (i, (name, summary)) in profiles.into_iter().enumerate() {
                    let active = *name == tuned.active;
                    let n = name.clone();
                    let store = self.store.clone();
                    pills = pills.child(
                        btn(("tuned", i), name.clone(), active, cx)
                            .tooltip(tooltip(summary.clone()))
                            .on_click(move |_, _, cx| store.read(cx).act(Action::SwitchTuned(n.clone()))),
                    );
                }
                col = col.child(pills).child(
                    div()
                        .id("tuned-more")
                        .text_size(t.metrics().text_xs)
                        .text_color(t.accent)
                        .cursor_pointer()
                        .child(if self.show_all_profiles { "Fewer profiles" } else { "All profiles…" })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_all_profiles = !this.show_all_profiles;
                            cx.notify();
                        })),
                );
            }
            None => {
                col = col.child(section("POWER / PERFORMANCE PROFILE", cx)).child(hint(
                    format!("tuned: {}. The power-profile switch in Controls still works.", st.tuned_error),
                    cx,
                ));
            }
        }
        if controls_only {
            return col.into_any_element();
        }
        let c = &st.cpu;
        col = col.child(section("CPU FREQUENCY (read-only)", cx));
        let mhz = |k: Option<u64>| k.map(|k| format!("{:.2} GHz", k as f64 / 1e6));
        let rows = [
            locked("Driver", c.driver.clone(), cx),
            locked("Governor", c.governor.clone(), cx),
            locked("EPP", c.epp.clone(), cx),
            locked("amd-pstate", c.pstate_mode.clone(), cx),
            locked("Boost", c.boost.map(|b| if b { "on".into() } else { "off".into() }), cx),
            locked(
                "Max freq",
                mhz(c.max_khz).map(|m| match mhz(c.hw_max_khz) {
                    Some(hw) if c.hw_max_khz != c.max_khz => format!("{m} (hw {hw})"),
                    _ => m,
                }),
                cx,
            ),
            locked("SMT", c.smt.clone(), cx),
        ];
        for r in rows.into_iter().flatten() {
            col = col.child(r);
        }
        col.into_any_element()
    }

    fn gpu(&mut self, controls_only: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = cx.theme().clone();
        let st = self.store.read(cx).state.clone();
        let mut col = div().flex().flex_col().gap(px(4.));
        match &st.lact.status {
            LactStatus::Connected => {}
            other => {
                let (title, how) = match other {
                    LactStatus::NotInstalled => (
                        "GPU tuning uses LACT (not installed)",
                        "Install once: sudo dnf install lact && sudo systemctl enable --now lactd. \
                         It runs as a system service; Vantage just talks to it.",
                    ),
                    LactStatus::NoAccess => (
                        "LACT is running, but this user may not use it",
                        "Add your user to LACT's admin group (wheel by default, see /etc/lact/config.yaml), \
                         then log out and in.",
                    ),
                    _ => ("Can't reach LACT", ""),
                };
                col = col
                    .child(div().text_size(t.metrics().text_sm).text_color(t.text).child(title))
                    .child(hint(how, cx));
                if let LactStatus::Error(e) = other {
                    col = col.child(hint(e.clone(), cx));
                }
                // Still show what sysfs tells us, locked.
                for g in st.gpus.iter().filter(|_| !controls_only) {
                    col = col.child(section(format!("{} (read-only)", g.card), cx));
                    if let Some(r) = locked("Perf level", g.perf_level.clone(), cx) {
                        col = col.child(r);
                    }
                    if let Some(r) = locked("Power cap", g.power_cap.map(|w| format!("{w:.0} W")), cx) {
                        col = col.child(r);
                    }
                }
                return col.into_any_element();
            }
        }
        if st.lact.gpus.is_empty() {
            return unavailable("LACT found no GPUs", cx).into_any_element();
        }

        // Pending change: keep or revert (LACT reverts on its own if we don't answer).
        if let Some(until) = st.lact_pending_until {
            let left = until.saturating_duration_since(Instant::now()).as_secs() + 1;
            let (s1, s2) = (self.store.clone(), self.store.clone());
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .p(px(6.))
                    .rounded(t.metrics().radius_small)
                    .bg(t.warn.opacity(0.15))
                    .child(
                        div()
                            .flex_1()
                            .text_size(t.metrics().text_sm)
                            .child(format!("Keep these GPU settings? Reverting in {left}s")),
                    )
                    .child(
                        btn("lact-keep", "Keep", true, cx)
                            .on_click(move |_, _, cx| s1.read(cx).act(Action::LactConfirm(true))),
                    )
                    .child(
                        btn("lact-revert", "Revert", false, cx)
                            .on_click(move |_, _, cx| s2.read(cx).act(Action::LactConfirm(false))),
                    ),
            );
        }

        for (gi, g) in st.lact.gpus.iter().enumerate() {
            let mut head = div().flex().items_center().gap(px(6.)).child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(t.metrics().text_sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(g.name.clone()),
            );
            if let Some(c) = g.temp_c {
                head = head.child(chip(format!("{c:.0}°C"), t.temp_color(c as f32), cx));
            }
            if let Some(w) = g.power_now {
                head = head.child(chip(format!("{w:.0} W"), t.info, cx));
            }
            col = col.child(head);

            // Power cap: stepped, clamped to the device's own range.
            if let (Some(cap), Some(lo), Some(hi)) = (g.power_cap, g.power_cap_min, g.power_cap_max) {
                let step = ((hi - lo) / 20.0).max(5.0).round();
                let id = g.id.clone();
                let (sa, sb, sc) = (self.store.clone(), self.store.clone(), self.store.clone());
                let (ia, ib, ic) = (id.clone(), id.clone(), id.clone());
                col = col
                    .child(section("POWER LIMIT", cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(btn(("pc-down", gi), "−", false, cx).on_click(move |_, _, cx| {
                                sa.read(cx)
                                    .act(Action::Lact { gpu: ia.clone(), edit: Edit::PowerCap(cap - step) })
                            }))
                            .child(
                                div()
                                    .min_w(px(64.))
                                    .text_size(t.metrics().text_md)
                                    .font_family(t.mono_font_family.clone())
                                    .child(format!("{cap:.0} W")),
                            )
                            .child(btn(("pc-up", gi), "+", false, cx).on_click(move |_, _, cx| {
                                sb.read(cx)
                                    .act(Action::Lact { gpu: ib.clone(), edit: Edit::PowerCap(cap + step) })
                            }))
                            .child(btn(("pc-reset", gi), "Default", false, cx).on_click(move |_, _, cx| {
                                sc.read(cx).act(Action::Lact { gpu: ic.clone(), edit: Edit::ResetPowerCap })
                            })),
                    )
                    .child(hint(
                        format!(
                            "Range {lo:.0}–{hi:.0} W{}",
                            g.power_cap_default.map(|d| format!(", default {d:.0} W")).unwrap_or_default()
                        ),
                        cx,
                    ));
            }

            // Performance level (AMD).
            if let Some(level) = &g.perf_level {
                let levels = ["auto", "low", "high"];
                let sel = levels.iter().position(|l| l == level).unwrap_or(usize::MAX);
                let store = self.store.clone();
                let id = g.id.clone();
                col = col.child(section("PERFORMANCE LEVEL", cx)).child(segmented(
                    format!("perf-{gi}"),
                    &["Auto", "Low", "High"],
                    sel,
                    move |i, _, cx| {
                        store
                            .read(cx)
                            .act(Action::Lact { gpu: id.clone(), edit: Edit::PerfLevel(levels[i].into()) })
                    },
                    cx,
                ));
            }

            // Fans: presets only; every curve reaches 100% by 85 °C.
            let store = self.store.clone();
            let id = g.id.clone();
            let labels: Vec<&str> = FanPreset::ALL.iter().map(|p| p.label()).collect();
            col = col
                .child(section("FANS", cx))
                .child(segmented(
                    format!("fan-{gi}"),
                    &labels,
                    if g.fan_custom { usize::MAX } else { 0 },
                    move |i, _, cx| {
                        store
                            .read(cx)
                            .act(Action::Lact { gpu: id.clone(), edit: Edit::Fan(FanPreset::ALL[i]) })
                    },
                    cx,
                ))
                .child(hint(
                    format!(
                        "{}{}",
                        if g.fan_custom { "Custom curve active. " } else { "Firmware control. " },
                        g.fan_rpm.map(|r| format!("{r} RPM")).unwrap_or_default()
                    ),
                    cx,
                ));
        }
        col = col.child(hint(
            "Clock / voltage tuning: use the LACT app. Changes revert automatically unless you press Keep.",
            cx,
        ));
        col.into_any_element()
    }

    fn gaming(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = cx.theme().clone();
        let st = self.store.read(cx).state.clone();
        let gm = &st.gamemode;
        let mut col = div().flex().flex_col().gap(px(4.));
        match &gm.steam_game {
            Some(game) => {
                let in_gm = gm.registered.iter().any(|g| g.pid == game.pid);
                let pid = game.pid;
                let store = self.store.clone();
                col = col
                    .child(
                        div()
                            .text_size(t.metrics().text_sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("▶ {} (pid {})", game.name, game.pid)),
                    )
                    .child(section("GAMEMODE", cx));
                if gm.available {
                    col = col.child(
                        btn(
                            "gm-toggle",
                            if in_gm { "GameMode on: turn off" } else { "Turn GameMode on" },
                            !in_gm,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            store.read(cx).act(if in_gm {
                                Action::GameModeUnregister(pid)
                            } else {
                                Action::GameModeRegister(pid)
                            })
                        }),
                    );
                } else {
                    col = col.child(hint("GameMode isn't installed (sudo dnf install gamemode).", cx));
                }
                let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
                let (first, second) = affinity::halves(n);
                let opts: [(&str, Vec<usize>); 3] =
                    [("All cores", Vec::new()), ("First half", first), ("Second half", second)];
                let mut row = div().flex().flex_wrap().gap(px(4.));
                for (i, (label, cpus)) in opts.into_iter().enumerate() {
                    let store = self.store.clone();
                    row =
                        row.child(btn(("aff", i), label, false, cx).on_click(move |_, _, cx| {
                            store.read(cx).act(Action::Affinity(pid, cpus.clone()))
                        }));
                }
                col = col.child(section("CPU CORES", cx)).child(row).child(hint(
                    "On dual-CCD Ryzen X3D, the half with the V-Cache is usually best for games. Resets when the game restarts.",
                    cx,
                ));
            }
            None => {
                col = col.child(hint("No Steam game running. Start one and its controls appear here.", cx));
            }
        }
        let others: Vec<_> =
            gm.registered.iter().filter(|g| Some(g.pid) != gm.steam_game.as_ref().map(|s| s.pid)).collect();
        if !others.is_empty() {
            col = col.child(section("ALSO IN GAMEMODE", cx));
            for g in others {
                col = col.child(kv(g.name.clone(), g.pid.to_string(), cx));
            }
        }
        col = col.child(section("LAST SESSION FPS (MangoHud)", cx));
        match &st.mangohud {
            Some(s) => {
                let ago = SystemTime::now()
                    .duration_since(s.when)
                    .map(|d| vantage_core::format::uptime(d))
                    .unwrap_or_default();
                col = col
                    .child(kv(
                        if s.game.is_empty() { "Game".into() } else { s.game.clone() },
                        format!("{ago} ago"),
                        cx,
                    ))
                    .child(kv("Average", format!("{:.0} fps", s.avg_fps), cx))
                    .child(kv("1% low", format!("{:.0} fps", s.low_1pct), cx));
            }
            None => {
                col = col.child(hint("Turn on MangoHud logging (output_folder + autostart_log in MangoHud.conf) to see FPS here.", cx));
            }
        }
        col.into_any_element()
    }
}
