//! Dashboard panels for desktop controls. Content only; the dashboard draws
//! the card chrome. All panels observe the shared [`DesktopStore`].

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    App, AppContext as _, Context, ElementId, Entity, FontWeight, Hsla, IntoElement, ParentElement, Render,
    ScrollWheelEvent, SharedString, Stateful, Styled, Window, div, prelude::*, px, relative,
};
use vantage_core::format;
use vantage_ui::widgets::{chip, icon_button, kv, label, mono, segmented, tooltip, unavailable};
use vantage_ui::{ActiveTheme, Icon, PanelDescriptor, PanelRegistry};

use crate::DesktopStore;
use crate::model::{DesktopCommand, Permission, PowerAction};
use crate::service::Visibility;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Controls,
    Devices,
    Power,
    Gaming,
}

pub fn register(store: Entity<DesktopStore>, cx: &mut App) {
    let panels = [
        ("desktop.controls", "Controls", Icon::Volume, (2, 2), Kind::Controls),
        ("desktop.devices", "Devices", Icon::Network, (1, 1), Kind::Devices),
        ("desktop.power", "Session", Icon::Settings, (1, 1), Kind::Power),
        ("desktop.gaming", "Gaming", Icon::Play, (1, 2), Kind::Gaming),
    ];
    for (id, title, icon, span, kind) in panels {
        let store = store.clone();
        PanelRegistry::register(
            cx,
            PanelDescriptor::new(id, title, icon, span, move |_, cx| {
                let store = store.clone();
                cx.new(|cx| DesktopPanel::new(store, kind, cx)).into()
            }),
        );
    }
}

pub struct DesktopPanel {
    store: Entity<DesktopStore>,
    kind: Kind,
    /// Power action waiting for its confirming second click.
    armed: Option<PowerAction>,
    vis: Arc<Visibility>,
}

impl DesktopPanel {
    pub fn new(store: Entity<DesktopStore>, kind: Kind, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let s = store.read(cx);
        let vis = s.visibility().clone();
        let counter = if kind == Kind::Gaming { &vis.gaming } else { &vis.controls };
        // First visible panel: poll right away instead of waiting a cycle.
        if counter.fetch_add(1, Ordering::Relaxed) == 0 {
            s.service().send(DesktopCommand::Refresh);
        }
        Self { store, kind, armed: None, vis }
    }

    fn send(&self, c: DesktopCommand, cx: &mut App) {
        self.store.update(cx, |s, cx| s.send(c, cx));
    }
}

impl Drop for DesktopPanel {
    fn drop(&mut self) {
        let c = if self.kind == Kind::Gaming { &self.vis.gaming } else { &self.vis.controls };
        // Saturating decrement. (`fetch_update` is deprecated on newer Rust in
        // favour of `try_update`, which older toolchains don't have.)
        let mut cur = c.load(Ordering::Relaxed);
        while cur > 0 {
            match c.compare_exchange_weak(cur, cur - 1, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Render for DesktopPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.kind {
            Kind::Controls => self.controls(cx).into_any_element(),
            Kind::Devices => self.devices(cx).into_any_element(),
            Kind::Power => self.power(cx).into_any_element(),
            Kind::Gaming => self.gaming(cx).into_any_element(),
        }
    }
}

fn col() -> gpui::Div {
    div().size_full().flex().flex_col().gap(px(6.)).overflow_hidden()
}

fn row() -> gpui::Div {
    div().flex().flex_row().items_center().gap(px(6.))
}

const SLIDER_STEPS: usize = 20;

/// A meter you can click (20 steps) or scroll (±2%) to set. `on_set` gets the
/// new fraction 0..=1.
fn slider(
    id: &'static str,
    key: usize,
    fraction: f32,
    color: Hsla,
    on_set: impl Fn(f32, &mut App) + Clone + 'static,
    cx: &App,
) -> Stateful<gpui::Div> {
    let t = cx.theme();
    let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    let mut zones = div().absolute().inset_0().flex().flex_row();
    for i in 0..SLIDER_STEPS {
        let on_set = on_set.clone();
        zones = zones.child(
            div()
                .id(ElementId::NamedInteger(format!("{id}-{key}").into(), i as u64))
                .flex_1()
                .h_full()
                .cursor_pointer()
                .on_click(move |_, _, cx| on_set((i + 1) as f32 / SLIDER_STEPS as f32, cx)),
        );
    }
    let on_scroll = on_set.clone();
    div()
        .id(ElementId::NamedInteger(id.into(), key as u64))
        .relative()
        .flex_1()
        .h(px(14.))
        .flex()
        .items_center()
        .on_scroll_wheel(move |e: &ScrollWheelEvent, _, cx| {
            let dy = e.delta.pixel_delta(px(16.)).y;
            if dy != px(0.) {
                let step = if dy > px(0.) { 0.02 } else { -0.02 };
                on_scroll((f + step).clamp(0.0, 1.0), cx);
            }
        })
        .child(
            div()
                .h(px(6.))
                .w_full()
                .rounded_full()
                .bg(t.surface_hover)
                .child(div().h_full().w(relative(f)).rounded_full().bg(color)),
        )
        .child(zones)
}

/// A pill toggle: accent-tinted when on. Disabled when `perm` is `No`.
fn pill(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on: bool,
    perm: Permission,
    cx: &App,
) -> Stateful<gpui::Div> {
    let t = cx.theme();
    let m = t.metrics();
    let mut text: String = text.into().to_string();
    if perm == Permission::NeedsAuth {
        text.push_str(" 🔒");
    }
    let d = div()
        .id(id)
        .px(px(8.))
        .py(px(3.))
        .rounded(m.radius_small)
        .text_size(m.text_sm)
        .whitespace_nowrap()
        .overflow_hidden()
        .child(text);
    match (perm, on) {
        (Permission::No, _) => d.bg(t.surface_hover).text_color(t.text_faint),
        (_, true) => d
            .bg(t.accent.opacity(0.2))
            .text_color(t.text)
            .cursor_pointer()
            .hover(|s| s.bg(t.accent.opacity(0.3))),
        (_, false) => {
            d.bg(t.surface_hover).text_color(t.text_muted).cursor_pointer().hover(|s| s.text_color(t.text))
        }
    }
}

fn strength_bars(s: u8) -> &'static str {
    match s {
        0..=24 => "▂",
        25..=49 => "▂▄",
        50..=74 => "▂▄▆",
        _ => "▂▄▆█",
    }
}

impl DesktopPanel {
    fn controls(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let st = self.store.read(cx).state.clone();
        let mut c = col();

        // Volume + output device.
        match &st.audio {
            Ok(a) => {
                if let Some(sink) = a.default_sink() {
                    let store = self.store.clone();
                    let mute_icon = if sink.muted { Icon::VolumeMute } else { Icon::Volume };
                    c = c.child(
                        row()
                            .child(icon_button("vol-mute", mute_icon, px(14.), cx).on_click(
                                cx.listener(|this, _, _, cx| this.send(DesktopCommand::ToggleMute, cx)),
                            ))
                            .child(slider(
                                "vol",
                                0,
                                if sink.muted { 0.0 } else { sink.volume },
                                if sink.muted { t.text_faint } else { t.accent },
                                move |f, cx| {
                                    store.update(cx, |s, cx| s.send(DesktopCommand::SetVolume(f), cx))
                                },
                                cx,
                            ))
                            .child(
                                mono(
                                    if sink.muted {
                                        "muted".into()
                                    } else {
                                        format!("{:.0}%", sink.volume * 100.0)
                                    },
                                    cx,
                                )
                                .w(px(40.))
                                .text_size(m.text_sm)
                                .text_color(t.text_muted),
                            ),
                    );
                }
                if a.sinks.len() > 1 {
                    let mut outs = row().flex_wrap().gap(px(4.));
                    for (i, s) in a.sinks.iter().enumerate() {
                        let name = s.name.clone();
                        outs = outs.child(
                            pill(
                                ("sink", i),
                                short_device(&s.description),
                                s.name == a.default_sink,
                                Permission::Yes,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(DesktopCommand::SetDefaultSink(name.clone()), cx)
                            })),
                        );
                    }
                    c = c.child(outs);
                }
            }
            Err(e) => {
                c = c.child(
                    row()
                        .child(Icon::VolumeMute.el().size(px(14.)).text_color(t.text_faint))
                        .child(label(e.clone(), cx)),
                )
            }
        }

        // Brightness, one slider per display.
        if let Ok(displays) = &st.displays {
            for (i, d) in displays.iter().enumerate() {
                let store = self.store.clone();
                let (id, max) = (d.id.clone(), d.max);
                c = c.child(
                    row()
                        .child(
                            div()
                                .w(px(22.))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .child(Icon::Sun.el().size(px(14.)).text_color(t.text_muted)),
                        )
                        .child(slider(
                            "bright",
                            i,
                            d.fraction(),
                            t.warn,
                            move |f, cx| {
                                // Never 0: on some panels that's fully off.
                                let value = ((f * max as f32).round() as u32).clamp(1, max.max(1));
                                store.update(cx, |s, cx| {
                                    s.send(DesktopCommand::SetBrightness { display: id.clone(), value }, cx)
                                })
                            },
                            cx,
                        ))
                        .child(
                            mono(format!("{:.0}%", d.fraction() * 100.0), cx)
                                .w(px(40.))
                                .text_size(m.text_sm)
                                .text_color(t.text_muted),
                        ),
                );
                if displays.len() > 1 {
                    c = c.child(label(d.label.clone(), cx).ml(px(28.)).mt(px(-6.)));
                }
            }
        }

        // Toggles.
        let mut toggles = row().flex_wrap().gap(px(4.));
        if let Ok(w) = &st.wifi {
            if w.has_adapter {
                let perm = if w.hardware_enabled { w.toggle } else { Permission::No };
                let mut text = "Wi-Fi".to_string();
                if w.enabled
                    && w.connection_type.as_deref() == Some("wifi")
                    && let Some(n) = &w.connection
                {
                    text = format!("{n} {}", w.strength.map(strength_bars).unwrap_or(""));
                } else if !w.hardware_enabled {
                    text = "Wi-Fi (hw off)".into();
                }
                let on = w.enabled;
                toggles = toggles.child(pill("wifi", text, on, perm, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if perm != Permission::No {
                            this.send(DesktopCommand::SetWifi(!on), cx)
                        }
                    },
                )));
            } else if let Some(n) = &w.connection {
                toggles = toggles.child(pill("net", format!("⇅ {n}"), true, Permission::No, cx));
            }
        }
        if let Ok(b) = &st.bluetooth {
            let on = b.powered;
            let n = b.devices.iter().filter(|d| d.connected).count();
            let text = if on && n > 0 { format!("Bluetooth · {n}") } else { "Bluetooth".into() };
            toggles = toggles.child(pill("bt", text, on, Permission::Yes, cx).on_click(
                cx.listener(move |this, _, _, cx| this.send(DesktopCommand::SetBluetooth(!on), cx)),
            ));
        }
        if let Ok(b) = &st.battery {
            let color = if b.percent < 15.0 && b.state != crate::model::ChargeState::Charging {
                t.bad
            } else if b.state == crate::model::ChargeState::Charging {
                t.good
            } else {
                t.text_muted
            };
            let mut text = format!("{:.0}% {}", b.percent, b.state.label());
            if let Some(d) = b.time_left {
                text.push_str(&format!(" · {}", short_duration(d)));
            }
            toggles = toggles.child(chip(text, color, cx));
        }
        c = c.child(toggles);

        // Power profile.
        if let Ok(pp) = &st.power_profiles
            && pp.available.len() > 1
        {
            let labels: Vec<&str> = pp.available.iter().map(|p| profile_label(p)).collect();
            let selected = pp.available.iter().position(|p| *p == pp.active).unwrap_or(usize::MAX);
            let names = pp.available.clone();
            let store = self.store.clone();
            let seg = segmented(
                "profile",
                &labels,
                selected,
                move |i, _, cx| {
                    if let Some(n) = names.get(i) {
                        let n = n.clone();
                        store.update(cx, |s, cx| s.send(DesktopCommand::SetPowerProfile(n), cx));
                    }
                },
                cx,
            );
            c = c.child(seg);
        }

        if let Some(e) = &st.last_error {
            c = c.child(div().text_size(m.text_xs).text_color(t.bad).truncate().child(e.clone()));
        }
        c
    }

    fn devices(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let st = &self.store.read(cx).state;
        let mut list = div().id("dev-list").flex().flex_col().gap(px(3.)).overflow_y_scroll().flex_1();
        let mut names: Vec<String> = Vec::new();
        let mut any = false;
        if let Ok(bt) = &st.bluetooth {
            for d in &bt.devices {
                any = true;
                names.push(d.name.to_lowercase());
                let mut r = row().justify_between().text_size(t.metrics().text_sm).child(
                    row()
                        .overflow_hidden()
                        .child(div().text_color(if d.connected { t.good } else { t.text_faint }).child("●"))
                        .child(
                            div()
                                .truncate()
                                .text_color(if d.connected { t.text } else { t.text_muted })
                                .child(d.name.clone()),
                        ),
                );
                if let Some(b) = d.battery {
                    r = r.child(chip(format!("{b}%"), battery_color(b as f32, &t), cx));
                }
                list = list.child(r);
            }
        }
        for p in &st.peripherals {
            if names.iter().any(|n| *n == p.name.to_lowercase()) {
                continue;
            }
            any = true;
            let mut r = row().justify_between().text_size(t.metrics().text_sm).child(
                row()
                    .overflow_hidden()
                    .child(div().text_color(t.good).child("●"))
                    .child(div().truncate().text_color(t.text).child(p.name.clone()))
                    .child(label(p.kind, cx)),
            );
            if let Some(b) = p.percent {
                r = r.child(chip(format!("{b:.0}%"), battery_color(b, &t), cx));
            }
            list = list.child(r);
        }
        if !any {
            let why = match &st.bluetooth {
                Err(e) => e.clone(),
                Ok(b) if !b.powered => "Bluetooth is off".into(),
                Ok(_) => "No paired devices".into(),
            };
            return unavailable(why, cx).into_any_element();
        }
        col().child(list).into_any_element()
    }

    fn power(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let caps = self.store.read(cx).state.power.clone();
        let mut grid = div().size_full().flex().flex_row().flex_wrap().gap(px(4.)).content_start();
        for (i, a) in PowerAction::ALL.into_iter().enumerate() {
            let perm = caps.get(a);
            let enabled = matches!(perm, Some(Permission::Yes | Permission::NeedsAuth));
            let armed = self.armed == Some(a);
            let text =
                if armed { format!("Confirm {}?", a.label().to_lowercase()) } else { a.label().to_string() };
            let mut b = div()
                .id(("power", i))
                .flex()
                .flex_col()
                .min_w(px(78.))
                .flex_1()
                .px(px(8.))
                .py(px(5.))
                .rounded(m.radius_small)
                .text_size(m.text_sm)
                .child(div().whitespace_nowrap().child(text));
            b = match perm {
                Some(Permission::NeedsAuth) => b.child(label("needs password", cx)),
                None | Some(Permission::No) => b.child(label("unavailable", cx)),
                _ => b,
            };
            b = if !enabled {
                b.bg(t.surface_hover).text_color(t.text_faint)
            } else if armed {
                b.bg(t.bad.opacity(0.25)).text_color(t.bad).cursor_pointer()
            } else {
                b.bg(t.surface_hover)
                    .text_color(t.text_muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(t.text).bg(t.border_strong))
            };
            let tip = match perm {
                Some(Permission::NeedsAuth) => Some("Your system will ask for your password (polkit)"),
                Some(Permission::No) => Some("Not allowed for this user on this system"),
                None => Some("Session manager (logind) not reachable"),
                Some(Permission::Yes) if a.needs_confirm() => Some("Click twice to confirm"),
                Some(Permission::Yes) => None,
            };
            if let Some(tip) = tip {
                b = b.tooltip(tooltip(tip));
            }
            if enabled {
                b = b.on_click(cx.listener(move |this, _, _, cx| this.click_power(a, cx)));
            }
            grid = grid.child(b);
        }
        grid
    }

    fn click_power(&mut self, a: PowerAction, cx: &mut Context<Self>) {
        if !a.needs_confirm() || self.armed == Some(a) {
            self.armed = None;
            self.send(DesktopCommand::Power(a), cx);
        } else {
            self.armed = Some(a);
            // Disarm after a few seconds.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = this.update(cx, |p, cx| {
                    if p.armed == Some(a) {
                        p.armed = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn gaming(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let store = self.store.read(cx);
        if !store.gaming_loaded {
            return unavailable("Looking for games…", cx).into_any_element();
        }
        let g = store.gaming.clone();
        if !g.steam_found {
            return unavailable("Steam not found (native or Flatpak)", cx).into_any_element();
        }
        let mut c = col();
        let running: Vec<(u32, String)> = g.running_games().map(|(id, n)| (id, n.to_string())).collect();
        let mut head = row().justify_between();
        head = match running.first() {
            Some((_, name)) => head.child(
                div()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(m.text_md)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .truncate()
                            .child(name.clone()),
                    )
                    .child(label("now playing", cx)),
            ),
            None => head.child(label("No game running", cx)),
        };
        if let Some(n) = g.gamemode_clients {
            head = head.child(chip(
                if n > 0 { "GameMode on" } else { "GameMode idle" },
                if n > 0 { t.good } else { t.text_faint },
                cx,
            ));
        }
        c = c.child(head);

        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut list = div().id("game-list").flex().flex_col().gap(px(2.)).overflow_y_scroll().flex_1();
        for (i, game) in g.library.iter().take(30).enumerate() {
            let id = game.app_id;
            let is_running = g.running.contains(&id);
            list = list.child(
                row()
                    .justify_between()
                    .px(px(2.))
                    .rounded(m.radius_small)
                    .hover(|s| s.bg(t.surface_hover))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_size(m.text_sm)
                                    .text_color(t.text)
                                    .truncate()
                                    .child(game.name.clone()),
                            )
                            .child(label(
                                format!(
                                    "{} · {}",
                                    last_played(game.last_played, now),
                                    format::bytes(game.size_on_disk)
                                ),
                                cx,
                            )),
                    )
                    .child(if is_running {
                        chip("running", t.good, cx).into_any_element()
                    } else {
                        icon_button(("launch", i), Icon::Play, px(12.), cx)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(DesktopCommand::LaunchGame(id), cx)
                            }))
                            .into_any_element()
                    }),
            );
        }
        if g.library.is_empty() {
            c = c.child(unavailable("No installed Steam games", cx));
        } else {
            c = c.child(kv("Installed", g.library.len().to_string(), cx)).child(list);
        }
        c.into_any_element()
    }
}

fn battery_color(p: f32, t: &vantage_ui::Theme) -> Hsla {
    if p < 15.0 {
        t.bad
    } else if p < 35.0 {
        t.warn
    } else {
        t.good
    }
}

fn profile_label(p: &str) -> &str {
    match p {
        "power-saver" => "Saver",
        "balanced" => "Balanced",
        "performance" => "Performance",
        other => other,
    }
}

/// "Starship/Matisse HD Audio Controller Analog Stereo" → "Analog Stereo"-ish
/// short names that fit a pill.
pub fn short_device(desc: &str) -> String {
    const MAX: usize = 22;
    if desc.chars().count() <= MAX {
        return desc.to_string();
    }
    // Prefer the tail (it's the distinguishing part: "Digital Stereo (HDMI 2)").
    let tail: String = desc.chars().rev().take(MAX - 1).collect::<Vec<_>>().into_iter().rev().collect();
    format!("…{}", tail.trim_start())
}

pub fn short_duration(d: Duration) -> String {
    let mins = d.as_secs() / 60;
    if mins >= 60 { format!("{}h{:02}", mins / 60, mins % 60) } else { format!("{mins}m") }
}

pub fn last_played(ts: u64, now: u64) -> String {
    if ts == 0 {
        return "never played".into();
    }
    let days = now.saturating_sub(ts) / 86_400;
    match days {
        0 => "today".into(),
        1 => "yesterday".into(),
        2..=30 => format!("{days} days ago"),
        _ => format!("{} months ago", days / 30),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        assert_eq!(short_device("Speakers"), "Speakers");
        let s = short_device("Starship/Matisse HD Audio Controller Digital Stereo (IEC958)");
        assert!(s.starts_with('…') && s.ends_with("(IEC958)") && s.chars().count() <= 22);
    }

    #[test]
    fn durations() {
        assert_eq!(short_duration(Duration::from_secs(80 * 60)), "1h20");
        assert_eq!(short_duration(Duration::from_secs(9 * 60)), "9m");
        assert_eq!(last_played(0, 100), "never played");
        assert_eq!(last_played(100, 100 + 86_400 * 3), "3 days ago");
    }
}
