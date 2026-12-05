//! Dashboard panels for system monitoring. One view type, [`SysPanel`],
//! renders whichever [`Kind`] it was built for; all of them observe the shared
//! [`SysmonStore`] so the sampler runs once no matter how many panels show.
//! The process table is its own view ([`crate::processes::ProcessPanel`]).
//!
//! Every panel measures itself and switches between a compact and an
//! expanded layout, so the same panel works in a 1×1 corner card and in a
//! full-screen dashboard.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, Hsla, IntoElement, ParentElement, Pixels, Render,
    SharedString, Size, Styled, Window, canvas, div, prelude::*, px, relative,
};
use vantage_core::format;
use vantage_ui::graph::{AreaGraph, BarGrid};
use vantage_ui::widgets::{chip, kv, label, meter, mono, stat, unavailable};
use vantage_ui::{ActiveTheme, Icon, PanelDescriptor, PanelRegistry};

use crate::processes::ProcessPanel;
use crate::sampler::Snapshot;
use crate::store::{HISTORY_LEN, SysmonStore};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cpu,
    Memory,
    Gpu,
    Network,
    Disks,
    System,
    Sensors,
}

pub fn register(store: Entity<SysmonStore>, cx: &mut App) {
    let panels = [
        ("sysmon.cpu", "CPU", Icon::Cpu, (2, 2), Kind::Cpu),
        ("sysmon.memory", "Memory", Icon::Memory, (1, 1), Kind::Memory),
        ("sysmon.gpu", "GPU", Icon::Gpu, (1, 1), Kind::Gpu),
        ("sysmon.network", "Network", Icon::Network, (1, 1), Kind::Network),
        ("sysmon.disks", "Disks", Icon::Disk, (1, 1), Kind::Disks),
        ("sysmon.system", "System", Icon::Settings, (1, 1), Kind::System),
        ("sysmon.sensors", "Sensors", Icon::Cpu, (1, 1), Kind::Sensors),
    ];
    for (id, title, icon, span, kind) in panels {
        let store = store.clone();
        PanelRegistry::register(
            cx,
            PanelDescriptor::new(id, title, icon, span, move |_, cx| {
                let store = store.clone();
                cx.new(|cx| SysPanel::new(store, kind, cx)).into()
            }),
        );
    }
    PanelRegistry::register(
        cx,
        PanelDescriptor::new("sysmon.processes", "Processes", Icon::Layout, (3, 2), move |window, cx| {
            let store = store.clone();
            cx.new(|cx| ProcessPanel::new(store, window, cx)).into()
        }),
    );
}

// ---------------------------------------------------------------- sizing

/// The panel's last laid-out size, measured by an invisible canvas. Starts
/// at zero, i.e. "compact", until the first frame has been laid out.
#[derive(Clone, Default)]
pub(crate) struct Measured(Rc<Cell<Size<Pixels>>>);

impl Measured {
    pub fn get(&self) -> Size<Pixels> {
        self.0.get()
    }
    pub fn w(&self) -> f32 {
        f32::from(self.get().width)
    }
    pub fn h(&self) -> f32 {
        f32::from(self.get().height)
    }
    /// An absolutely positioned probe; put it inside a `relative()` parent.
    pub fn probe(&self) -> impl IntoElement {
        let cell = self.0.clone();
        canvas(
            move |bounds, window, _| {
                let old = cell.get();
                // Ignore sub-pixel jitter so we never re-layout in a loop.
                if (old.width - bounds.size.width).abs() > px(1.)
                    || (old.height - bounds.size.height).abs() > px(1.)
                {
                    cell.set(bounds.size);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

// ---------------------------------------------------------------- view

pub struct SysPanel {
    store: Entity<SysmonStore>,
    kind: Kind,
    size: Measured,
    /// Selected GPU (index into `Snapshot::gpus`).
    gpu_ix: usize,
    /// Selected interface; `None` = all.
    iface: Option<String>,
    /// Selected disk device; `None` = all.
    disk: Option<String>,
}

impl SysPanel {
    pub fn new(store: Entity<SysmonStore>, kind: Kind, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store, kind, size: Measured::default(), gpu_ix: 0, iface: None, disk: None }
    }
}

impl Render for SysPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.store.read(cx).latest.is_none() {
            unavailable("Sampling…", cx).into_any_element()
        } else {
            match self.kind {
                Kind::Cpu => self.cpu(cx).into_any_element(),
                Kind::Memory => self.memory(cx).into_any_element(),
                Kind::Gpu => self.gpu(cx).into_any_element(),
                Kind::Network => self.network(cx).into_any_element(),
                Kind::Disks => self.disks(cx).into_any_element(),
                Kind::System => self.system(cx).into_any_element(),
                Kind::Sensors => self.sensors(cx).into_any_element(),
            }
        };
        div().relative().size_full().child(self.size.probe()).child(body)
    }
}

pub(crate) fn col() -> gpui::Div {
    div().size_full().flex().flex_col().gap(px(6.)).overflow_hidden()
}

pub(crate) fn row() -> gpui::Div {
    div().flex().flex_row().items_center().gap(px(6.))
}

fn graph_box(min_h: f32) -> gpui::Div {
    div().flex_1().min_h(px(min_h))
}

/// A clickable selector pill; `active` ones are tinted with the accent.
fn pill(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = cx.theme();
    let m = t.metrics();
    div()
        .id(gpui::ElementId::Name(id.into()))
        .px(px(6.))
        .py(px(1.))
        .rounded(m.radius_small)
        .text_size(m.text_xs)
        .whitespace_nowrap()
        .cursor_pointer()
        .bg(if active { t.accent.opacity(0.18) } else { t.surface_hover.opacity(0.5) })
        .text_color(if active { t.accent } else { t.text_muted })
        .hover(|s| s.bg(t.surface_hover))
        .child(text.into())
}

fn ghz(mhz: u64) -> String {
    format!("{:.1}", mhz as f32 / 1000.0)
}

impl SysPanel {
    fn snap<'a>(&self, cx: &'a App) -> (&'a SysmonStore, &'a Snapshot) {
        let store = self.store.read(cx);
        (store, store.latest.as_ref().expect("checked in render"))
    }

    // ------------------------------------------------------------ CPU

    fn cpu(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (w, h) = (self.size.w(), self.size.h());
        let (store, s) = self.snap(cx);
        let t = cx.theme();
        let mut chips = row().flex_wrap().justify_end();
        if s.cpu.avg_freq_mhz > 0 {
            chips = chips.child(chip(format!("{} GHz", ghz(s.cpu.avg_freq_mhz)), t.info, cx));
        }
        if let Some(temp) = s.cpu.temp_c {
            chips = chips.child(chip(format!("{temp:.0}°C"), t.temp_color(temp), cx));
        }
        if w > 300. {
            chips = chips.child(chip(
                format!("load {:.2} {:.2} {:.2}", s.cpu.load_avg[0], s.cpu.load_avg[1], s.cpu.load_avg[2]),
                t.text_muted,
                cx,
            ));
        }
        let head = row()
            .justify_between()
            .items_start()
            .child(stat(s.system.cpu_brand.clone(), format!("{:.0}%", s.cpu.total), cx))
            .child(chips);

        let graph = graph_box(30.).child(
            AreaGraph::new(HISTORY_LEN)
                .series(store.cpu_total.iter().collect(), t.load_color(s.cpu.total / 100.0))
                .max(100.0)
                .format(|v| format!("{v:.0}%")),
        );

        let n = s.cpu.per_core.len().max(1);
        // Expanded: one sparkline per core when there's room for ≥ 22 px each.
        let cols = ((w / 92.0) as usize).clamp(1, 16);
        let rows = n.div_ceil(cols);
        let cell_h = 34.0;
        let cores_h = rows as f32 * (cell_h + 4.0);
        let expanded = w >= 300. && h - 120.0 >= cores_h;

        let cores = if expanded {
            let mut grid = div().grid().grid_cols(cols as u16).gap(px(4.)).flex_none();
            for (i, hist) in store.per_core.iter().enumerate() {
                let v = s.cpu.per_core.get(i).copied().unwrap_or(0.0);
                let f = s.cpu.per_core_freq_mhz.get(i).copied().unwrap_or(0);
                grid = grid.child(
                    div()
                        .h(px(cell_h))
                        .flex()
                        .flex_col()
                        .rounded(t.metrics().radius_small)
                        .bg(t.surface_hover.opacity(0.35))
                        .px(px(4.))
                        .child(
                            row()
                                .justify_between()
                                .text_size(t.metrics().text_xs)
                                .child(mono(format!("{i}"), cx).text_color(t.text_faint))
                                .child(mono(format!("{v:>3.0}%"), cx).text_color(t.load_color(v / 100.0)))
                                .when(f > 0, |r| r.child(mono(ghz(f), cx).text_color(t.text_faint))),
                        )
                        .child(
                            div().flex_1().child(
                                AreaGraph::new(HISTORY_LEN / 2)
                                    .series(hist.iter().collect(), t.load_color(v / 100.0))
                                    .max(100.0)
                                    .grid(false)
                                    .format(move |v| format!("core {i} {v:.0}%")),
                            ),
                        ),
                );
            }
            grid.into_any_element()
        } else {
            let vals: Vec<f32> = s.cpu.per_core.iter().map(|v| v / 100.0).collect();
            div()
                .h(px(if h > 200. { 30. } else { 20. }))
                .flex_none()
                .child(BarGrid::new(vals))
                .into_any_element()
        };

        let mut c = col().child(head).child(graph).child(cores);
        if h > 260. && w > 300. {
            let i = &s.system;
            let mut facts = vec![format!(
                "{} threads{}",
                i.logical_cores,
                i.physical_cores.map(|p| format!(" · {p} cores")).unwrap_or_default()
            )];
            if s.cpu.max_freq_mhz > 0 {
                facts.push(format!("peak {} GHz", ghz(s.cpu.max_freq_mhz)));
            }
            if i.max_freq_mhz > 0 {
                facts.push(format!("max {} GHz", ghz(i.max_freq_mhz)));
            }
            if store.cpu_temp.len() > 1 {
                facts.push(format!("temp peak {:.0}°C", store.cpu_temp.max()));
            }
            c = c.child(label(facts.join("  ·  "), cx));
        }
        c
    }

    // ------------------------------------------------------------ Memory

    fn memory(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (w, h) = (self.size.w(), self.size.h());
        let (store, s) = self.snap(cx);
        let t = cx.theme();
        let m = &s.mem;
        let total = m.total.max(1) as f32;
        let frac = m.used as f32 / total;
        let cached = m.cached.unwrap_or(0).min(m.total.saturating_sub(m.used));

        // Stacked bar: used | cached | free.
        let used_color = t.load_color(frac);
        let stacked = div()
            .h(px(6.))
            .w_full()
            .flex()
            .rounded_full()
            .overflow_hidden()
            .bg(t.surface_hover)
            .child(div().h_full().w(relative(frac.clamp(0.0, 1.0))).bg(used_color))
            .child(div().h_full().w(relative(cached as f32 / total)).bg(t.chart[2].opacity(0.55)));

        let mut c = col()
            .child(
                row().justify_between().child(stat("RAM", format!("{:.0}%", frac * 100.0), cx)).child(
                    mono(format!("{} / {}", format::bytes(m.used), format::bytes(m.total)), cx)
                        .text_size(t.metrics().text_sm)
                        .text_color(t.text_muted),
                ),
            )
            .child(stacked);
        if h > 150. {
            let legend = |color: Hsla, name: &str, v: u64| {
                row()
                    .gap(px(4.))
                    .child(div().size(px(6.)).rounded_full().bg(color))
                    .child(label(format!("{name} {}", format::bytes(v)), cx))
            };
            let mut l = row().flex_wrap().gap(px(10.)).child(legend(used_color, "used", m.used));
            if m.cached.is_some() {
                l = l.child(legend(t.chart[2], "cached", cached));
            }
            l = l.child(legend(t.text_faint, "avail", m.available));
            if w > 320.
                && let Some(d) = m.dirty
            {
                l = l.child(label(format!("dirty {}", format::bytes(d)), cx));
            }
            c = c.child(l);
        }
        let mut graph =
            AreaGraph::new(HISTORY_LEN).labeled("ram", store.mem_pct.iter().collect(), t.chart[1]);
        if m.swap_total > 0 && store.swap_pct.max() > 0.0 {
            graph = graph.line(store.swap_pct.iter().collect(), t.chart[4]);
        }
        c = c.child(graph_box(20.).child(graph.max(100.0).format(|v| format!("{v:.0}%"))));
        if m.swap_total > 0 {
            let sf = m.swap_used as f32 / m.swap_total as f32;
            c = c
                .child(kv(
                    "Swap",
                    format!("{} / {}", format::bytes(m.swap_used), format::bytes(m.swap_total)),
                    cx,
                ))
                .child(meter(sf, t.chart[4], cx));
        }
        c
    }

    // ------------------------------------------------------------ GPU

    fn gpu(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (w, h) = (self.size.w(), self.size.h());
        let (store, s) = self.snap(cx);
        let t = cx.theme();
        if s.gpus.is_empty() {
            return unavailable("No GPU statistics exposed by the driver", cx).into_any_element();
        }
        let ix = self.gpu_ix.min(s.gpus.len() - 1);
        let g = &s.gpus[ix];

        let mut c = col();
        if s.gpus.len() > 1 {
            let mut sel = row().flex_wrap();
            for (i, gg) in s.gpus.iter().enumerate() {
                let short = short_gpu_name(&gg.name);
                sel = sel.child(pill(format!("gpu-{i}"), short, i == ix, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.gpu_ix = i;
                        cx.notify();
                    },
                )));
            }
            c = c.child(sel);
        }

        let mut chips = row();
        if let Some(temp) = g.temp_c {
            chips = chips.child(chip(format!("{temp:.0}°C"), t.temp_color(temp), cx));
        }
        if let Some(p) = g.power_w
            && w > 220.
        {
            chips = chips.child(chip(format!("{p:.0} W"), t.info, cx));
        }
        c = c.child(
            row()
                .justify_between()
                .items_start()
                .child(stat(
                    g.name.clone(),
                    g.usage.map(|u| format!("{u:.0}%")).unwrap_or_else(|| "n/a".into()),
                    cx,
                ))
                .child(chips),
        );

        if let (Some(_), Some(hist)) = (g.usage, store.gpu(&g.id)) {
            let mut graph =
                AreaGraph::new(HISTORY_LEN).labeled("gpu", hist.usage.iter().collect(), t.chart[2]);
            if g.mem_total.is_some() {
                graph = graph.line(hist.mem_pct.iter().collect(), t.chart[3]);
            }
            c = c.child(graph_box(20.).child(graph.max(100.0).format(|v| format!("{v:.0}%"))));
        } else {
            let why = match g.vendor.as_str() {
                v if v.contains("Intel") => {
                    "Intel GPU load needs perf privileges (not available without root)"
                }
                v if v.contains("NVIDIA") => "Install the NVIDIA driver's NVML (libnvidia-ml) for GPU load",
                _ => "Utilisation not exposed for this GPU",
            };
            c = c.child(div().flex_1().child(unavailable(why, cx)));
        }
        if let (Some(u), Some(tot)) = (g.mem_used, g.mem_total) {
            c = c
                .child(kv("VRAM", format!("{} / {}", format::bytes(u), format::bytes(tot)), cx))
                .child(meter(u as f32 / tot.max(1) as f32, t.chart[3], cx));
        }
        if h > 190. {
            if let Some(core) = g.core_mhz {
                let mem = g.mem_mhz.map(|m| format!(" · mem {m} MHz")).unwrap_or_default();
                c = c.child(kv("Clock", format!("{core} MHz{mem}"), cx));
            }
            if let Some(p) = g.power_w {
                let cap = g.power_cap_w.map(|c| format!(" / {c:.0} W")).unwrap_or_default();
                c = c.child(kv("Power", format!("{p:.0} W{cap}"), cx));
            }
            if let Some(f) = g.fan_rpm {
                c = c.child(kv("Fan", format!("{f} rpm"), cx));
            }
        }
        c.into_any_element()
    }

    // ------------------------------------------------------------ Network

    fn network(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (w, h) = (self.size.w(), self.size.h());
        let (store, s) = self.snap(cx);
        let t = cx.theme();
        let n = &s.net;
        // Interfaces worth offering: anything up with an address or traffic.
        let ifaces: Vec<_> =
            n.interfaces.iter().filter(|i| !i.addrs.is_empty() || i.total_rx + i.total_tx > 0).collect();
        let sel = self.iface.as_ref().and_then(|name| ifaces.iter().find(|i| &i.name == name).copied());

        let (rx, tx, hist_rx, hist_tx) = match sel.and_then(|i| store.ifaces.get(&i.name).map(|h| (i, h))) {
            Some((i, hst)) => (i.rx_bps, i.tx_bps, hst.read.iter().collect(), hst.write.iter().collect()),
            None => (n.rx_bps, n.tx_bps, store.net_rx.iter().collect(), store.net_tx.iter().collect()),
        };

        let mut c = col();
        if ifaces.len() > 1 && h > 130. {
            let mut pills = row().flex_wrap().child(pill("if-all", "all", sel.is_none(), cx).on_click(
                cx.listener(|this, _, _, cx| {
                    this.iface = None;
                    cx.notify();
                }),
            ));
            for i in ifaces.iter().take(if w > 320. { 6 } else { 3 }) {
                let name = i.name.clone();
                pills = pills.child(
                    pill(format!("if-{name}"), name.clone(), sel.is_some_and(|s| s.name == name), cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.iface = Some(name.clone());
                            cx.notify();
                        })),
                );
            }
            c = c.child(pills);
        }
        c = c
            .child(row().justify_between().child(stat("↓ download", format::rate(rx), cx)).child(stat(
                "↑ upload",
                format::rate(tx),
                cx,
            )))
            .child(
                graph_box(20.).child(
                    AreaGraph::new(HISTORY_LEN)
                        .labeled("↓", hist_rx, t.chart[1])
                        .labeled("↑", hist_tx, t.chart[4])
                        .mirrored()
                        .format(|v| format::rate(v as f64)),
                ),
            );
        let foot = match sel.or(ifaces.first().copied()) {
            Some(i) if sel.is_some() || ifaces.len() == 1 => {
                let addr = i.addrs.first().cloned().unwrap_or_else(|| "no address".into());
                format!(
                    "{}  ·  {addr}  ·  ↓ {}  ↑ {}",
                    i.name,
                    format::bytes(i.total_rx),
                    format::bytes(i.total_tx)
                )
            }
            _ => format!("total ↓ {}  ↑ {}", format::bytes(n.total_rx), format::bytes(n.total_tx)),
        };
        c = c.child(label(foot, cx));
        if let Some(i) = sel
            && h > 220.
        {
            for a in i.addrs.iter().skip(1).take(3) {
                c = c.child(label(a.clone(), cx));
            }
            if !i.mac.is_empty() && i.mac != "00:00:00:00:00:00" {
                c = c.child(label(format!("MAC {}", i.mac), cx));
            }
        }
        c
    }

    // ------------------------------------------------------------ Disks

    fn disks(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let h = self.size.h();
        let (store, s) = self.snap(cx);
        let t = cx.theme().clone();
        let sel = self.disk.as_ref().and_then(|d| s.disks.iter().find(|x| &x.name == d));
        let (r, w, hr, hw) = match sel.and_then(|d| store.disk_io.get(&d.name).map(|h| (d, h))) {
            Some((d, hst)) => {
                (d.read_bps, d.write_bps, hst.read.iter().collect(), hst.write.iter().collect())
            }
            None => (
                s.disk_read_bps,
                s.disk_write_bps,
                store.disk_read.iter().collect(),
                store.disk_write.iter().collect(),
            ),
        };
        let caption = sel.map(|d| d.mount.clone()).unwrap_or_else(|| "all disks".into());

        let mut list = div().id("disk-list").flex().flex_col().gap(px(2.)).overflow_y_scroll().flex_1();
        for d in &s.disks {
            let used = d.total.saturating_sub(d.available);
            let frac = used as f32 / d.total.max(1) as f32;
            let name = d.name.clone();
            let active = sel.is_some_and(|x| x.name == d.name);
            let io = if d.read_bps + d.write_bps >= 1024.0 {
                format!("R {}  W {}", format::rate(d.read_bps), format::rate(d.write_bps))
            } else {
                String::new()
            };
            let mut detail = format!("{} · {}", d.name, d.fs);
            if !d.other_mounts.is_empty() {
                detail.push_str(&format!(" · +{} mounts", d.other_mounts.len()));
            }
            if d.removable {
                detail.push_str(" · removable");
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("disk-{name}")))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .p(px(3.))
                    .rounded(t.metrics().radius_small)
                    .cursor_pointer()
                    .when(active, |d| d.bg(t.accent.opacity(0.10)))
                    .hover(|s| s.bg(t.surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.disk = if this.disk.as_ref() == Some(&name) { None } else { Some(name.clone()) };
                        cx.notify();
                    }))
                    .child(kv(
                        d.mount.clone(),
                        format!("{} / {}", format::bytes(used), format::bytes(d.total)),
                        cx,
                    ))
                    .child(meter(frac, t.load_color(frac), cx))
                    .when(h > 200., |el| {
                        el.child(row().justify_between().child(label(detail, cx)).child(label(io, cx)))
                    }),
            );
        }
        col()
            .child(
                row()
                    .justify_between()
                    .child(stat(format!("read · {caption}"), format::rate(r), cx))
                    .child(stat("write", format::rate(w), cx)),
            )
            .child(
                div().h(px(if h > 220. { 48. } else { 28. })).flex_none().child(
                    AreaGraph::new(HISTORY_LEN)
                        .labeled("R", hr, t.chart[2])
                        .labeled("W", hw, t.chart[3])
                        .mirrored()
                        .grid(false)
                        .format(|v| format::rate(v as f64)),
                ),
            )
            .child(list)
    }

    // ------------------------------------------------------------ System

    fn system(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let h = self.size.h();
        let (_, s) = self.snap(cx);
        let t = cx.theme();
        let i = &s.system;
        let cores = match i.physical_cores {
            Some(p) => format!("{p}C / {}T", i.logical_cores),
            None => format!("{}T", i.logical_cores),
        };
        let mut c = div()
            .id("system-info")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(3.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(t.metrics().text_md)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(i.hostname.clone()),
            )
            .child(kv("OS", i.os.clone(), cx))
            .child(kv("Kernel", format!("{} · {}", i.kernel, i.arch), cx));
        if let Some(d) = &i.desktop {
            c = c.child(kv("Desktop", d.clone(), cx));
        }
        c = c.child(kv("Uptime", format::uptime(i.uptime), cx)).child(kv("CPU", cores, cx));
        if h > 170. {
            c = c.child(kv("Memory", format::bytes(s.mem.total), cx));
            for g in &i.gpu_names {
                c = c.child(kv("GPU", short_gpu_name(g), cx));
            }
        }
        let procs = if s.thread_count > 0 {
            format!("{} · {} threads", s.process_count, s.thread_count)
        } else if s.process_count > 0 {
            s.process_count.to_string()
        } else {
            "—".into()
        };
        c = c.child(kv("Processes", procs, cx));

        for b in &s.batteries {
            let color = if b.percent < 15.0 {
                t.bad
            } else if b.percent < 30.0 {
                t.warn
            } else {
                t.good
            };
            let mut status = b.status.clone();
            if let Some(secs) = b.time_left_secs {
                status.push_str(&format!(" · {} left", format::uptime(std::time::Duration::from_secs(secs))));
            }
            c = c
                .child(div().h(px(4.)))
                .child(kv(
                    if s.batteries.len() > 1 { format!("Battery {}", b.name) } else { "Battery".into() },
                    format!("{:.0}%", b.percent),
                    cx,
                ))
                .child(meter(b.percent / 100.0, color, cx))
                .child(label(status, cx));
            if h > 220. {
                let mut extra = Vec::new();
                if let Some(p) = b.power_w {
                    extra.push(format!("{p:.1} W"));
                }
                if let Some(hl) = b.health {
                    extra.push(format!("health {:.0}%", hl * 100.0));
                }
                if let Some(cy) = b.cycles {
                    extra.push(format!("{cy} cycles"));
                }
                if !extra.is_empty() {
                    c = c.child(label(extra.join("  ·  "), cx));
                }
            }
        }
        c
    }

    // ------------------------------------------------------------ Sensors

    fn sensors(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, s) = self.snap(cx);
        let t = cx.theme();
        if s.sensors.is_empty() {
            return unavailable("No temperature sensors exposed (hwmon)", cx).into_any_element();
        }
        let mut list = div().id("sensor-list").size_full().flex().flex_col().gap(px(4.)).overflow_y_scroll();
        for sn in &s.sensors {
            let crit = sn.critical_c.unwrap_or(100.0);
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        row()
                            .justify_between()
                            .text_size(t.metrics().text_sm)
                            .child(div().truncate().text_color(t.text_muted).child(sn.label.clone()))
                            .child(
                                mono(format!("{:.0}°C", sn.temp_c), cx).text_color(t.temp_color(sn.temp_c)),
                            ),
                    )
                    .child(meter(sn.temp_c / crit, t.temp_color(sn.temp_c).opacity(0.9), cx)),
            );
        }
        list.into_any_element()
    }
}

/// "AMD Radeon RX 7800 XT (navi32, LLVM …)" → "Radeon RX 7800 XT".
pub(crate) fn short_gpu_name(name: &str) -> String {
    let base = name.split(['(', '[']).next().unwrap_or(name).trim();
    let base = base
        .trim_start_matches("Advanced Micro Devices, Inc. ")
        .trim_start_matches("AMD ")
        .trim_start_matches("NVIDIA ")
        .trim_start_matches("Intel Corporation ")
        .trim_start_matches("Intel ");
    if base.is_empty() { name.to_string() } else { base.to_string() }
}

#[cfg(test)]
mod tests {
    use super::short_gpu_name;

    #[test]
    fn gpu_names() {
        assert_eq!(short_gpu_name("AMD Radeon RX 7800 XT (radeonsi, navi32)"), "Radeon RX 7800 XT");
        assert_eq!(short_gpu_name("NVIDIA GeForce RTX 4070"), "GeForce RTX 4070");
        assert_eq!(short_gpu_name("GPU"), "GPU");
    }
}
