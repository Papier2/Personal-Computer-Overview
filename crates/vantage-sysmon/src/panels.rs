//! Dashboard panels for system monitoring. One view type, [`SysPanel`],
//! renders whichever [`Kind`] it was built for; all of them observe the shared
//! [`SysmonStore`] so the sampler runs once no matter how many panels show.

use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement, Render, SharedString,
    Styled, Window, div, prelude::*, px,
};
use vantage_core::format;
use vantage_ui::graph::{AreaGraph, BarGrid};
use vantage_ui::widgets::{chip, kv, label, meter, mono, stat, unavailable};
use vantage_ui::{ActiveTheme, Icon, PanelDescriptor, PanelRegistry};

use crate::store::{HISTORY_LEN, SysmonStore};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cpu,
    Memory,
    Gpu,
    Network,
    Disks,
    System,
    Processes,
}

pub fn register(store: Entity<SysmonStore>, cx: &mut App) {
    let panels = [
        ("sysmon.cpu", "CPU", Icon::Cpu, (2, 2), Kind::Cpu),
        ("sysmon.memory", "Memory", Icon::Memory, (1, 1), Kind::Memory),
        ("sysmon.gpu", "GPU", Icon::Gpu, (1, 1), Kind::Gpu),
        ("sysmon.network", "Network", Icon::Network, (1, 1), Kind::Network),
        ("sysmon.disks", "Disks", Icon::Disk, (1, 1), Kind::Disks),
        ("sysmon.system", "System", Icon::Settings, (1, 1), Kind::System),
        ("sysmon.processes", "Processes", Icon::Layout, (3, 2), Kind::Processes),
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcSort {
    Cpu,
    Mem,
}

pub struct SysPanel {
    store: Entity<SysmonStore>,
    kind: Kind,
    sort: ProcSort,
}

impl SysPanel {
    pub fn new(store: Entity<SysmonStore>, kind: Kind, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store, kind, sort: ProcSort::Cpu }
    }
}

impl Render for SysPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        if store.latest.is_none() {
            return unavailable("Sampling…", cx).into_any_element();
        }
        match self.kind {
            Kind::Cpu => cpu(store, cx).into_any_element(),
            Kind::Memory => memory(store, cx).into_any_element(),
            Kind::Gpu => gpu(store, cx).into_any_element(),
            Kind::Network => network(store, cx).into_any_element(),
            Kind::Disks => disks(store, cx).into_any_element(),
            Kind::System => system(store, cx).into_any_element(),
            Kind::Processes => self.processes(cx).into_any_element(),
        }
    }
}

fn col() -> gpui::Div {
    div().size_full().flex().flex_col().gap(px(6.)).overflow_hidden()
}

fn row() -> gpui::Div {
    div().flex().flex_row().items_center().gap(px(6.))
}

fn cpu(store: &SysmonStore, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let s = store.latest.as_ref().unwrap();
    let mut chips = row().flex_wrap();
    if s.cpu.avg_freq_mhz > 0 {
        chips = chips.child(chip(format!("{:.2} GHz", s.cpu.avg_freq_mhz as f32 / 1000.0), t.info, cx));
    }
    if let Some(temp) = s.cpu.temp_c {
        chips = chips.child(chip(format!("{temp:.0}°C"), t.temp_color(temp), cx));
    }
    chips = chips.child(chip(
        format!("load {:.2} {:.2} {:.2}", s.cpu.load_avg[0], s.cpu.load_avg[1], s.cpu.load_avg[2]),
        t.text_muted,
        cx,
    ));
    let cores: Vec<f32> = s.cpu.per_core.iter().map(|v| v / 100.0).collect();
    col()
        .child(
            row()
                .justify_between()
                .child(stat(s.system.cpu_brand.clone(), format!("{:.0}%", s.cpu.total), cx))
                .child(chips),
        )
        .child(
            div().flex_1().min_h(px(30.)).child(
                AreaGraph::new(HISTORY_LEN)
                    .series(store.cpu_total.iter().collect(), t.load_color(s.cpu.total / 100.0))
                    .max(100.0)
                    .format(|v| format!("{v:.0}%")),
            ),
        )
        .child(div().h(px(26.)).flex_none().child(BarGrid::new(cores)))
}

fn memory(store: &SysmonStore, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let m = &store.latest.as_ref().unwrap().mem;
    let frac = if m.total > 0 { m.used as f32 / m.total as f32 } else { 0.0 };
    let mut c = col()
        .child(
            row().justify_between().child(stat("RAM", format!("{:.0}%", frac * 100.0), cx)).child(
                mono(format!("{} / {}", format::bytes(m.used), format::bytes(m.total)), cx)
                    .text_size(t.metrics().text_sm)
                    .text_color(t.text_muted),
            ),
        )
        .child(meter(frac, t.load_color(frac), cx))
        .child(
            div().flex_1().min_h(px(20.)).child(
                AreaGraph::new(HISTORY_LEN)
                    .series(store.mem_pct.iter().collect(), t.chart[1])
                    .max(100.0)
                    .format(|v| format!("{v:.0}%")),
            ),
        );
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

fn gpu(store: &SysmonStore, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let s = store.latest.as_ref().unwrap();
    let Some(g) = s.gpus.first() else {
        return unavailable("No GPU statistics exposed by the driver", cx).into_any_element();
    };
    let mut head = row().justify_between().child(stat(
        g.name.clone(),
        g.usage.map(|u| format!("{u:.0}%")).unwrap_or_else(|| "n/a".into()),
        cx,
    ));
    if let Some(temp) = g.temp_c {
        head = head.child(chip(format!("{temp:.0}°C"), t.temp_color(temp), cx));
    }
    let mut c = col().child(head);
    if g.usage.is_some() {
        c = c.child(
            div().flex_1().min_h(px(20.)).child(
                AreaGraph::new(HISTORY_LEN)
                    .series(store.gpu_usage[0].iter().collect(), t.chart[2])
                    .line(store.gpu_mem_pct[0].iter().collect(), t.chart[3])
                    .max(100.0)
                    .format(|v| format!("{v:.0}%")),
            ),
        );
    } else {
        c = c.child(div().flex_1().child(unavailable("Utilisation not exposed for this GPU", cx)));
    }
    if let (Some(u), Some(tot)) = (g.mem_used, g.mem_total) {
        c = c.child(kv("VRAM", format!("{} / {}", format::bytes(u), format::bytes(tot)), cx)).child(meter(
            u as f32 / tot.max(1) as f32,
            t.chart[3],
            cx,
        ));
    }
    c.into_any_element()
}

fn network(store: &SysmonStore, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let n = &store.latest.as_ref().unwrap().net;
    let iface = n.interfaces.first().map(|i| i.0.clone()).unwrap_or_default();
    col()
        .child(row().justify_between().child(stat("↓ download", format::rate(n.rx_bps), cx)).child(stat(
            "↑ upload",
            format::rate(n.tx_bps),
            cx,
        )))
        .child(
            div().flex_1().min_h(px(20.)).child(
                AreaGraph::new(HISTORY_LEN)
                    .labeled("↓", store.net_rx.iter().collect(), t.chart[1])
                    .labeled("↑", store.net_tx.iter().collect(), t.chart[4])
                    .mirrored()
                    .format(|v| format::rate(v as f64)),
            ),
        )
        .child(label(
            format!("{iface}  ·  total ↓ {}  ↑ {}", format::bytes(n.total_rx), format::bytes(n.total_tx)),
            cx,
        ))
}

fn disks(store: &SysmonStore, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let s = store.latest.as_ref().unwrap();
    let mut list = div().id("disk-list").flex().flex_col().gap(px(6.)).overflow_y_scroll().flex_1();
    for d in &s.disks {
        let used = d.total.saturating_sub(d.available);
        let frac = used as f32 / d.total.max(1) as f32;
        list = list.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(kv(
                    d.mount.clone(),
                    format!("{} / {}", format::bytes(used), format::bytes(d.total)),
                    cx,
                ))
                .child(meter(frac, t.load_color(frac), cx)),
        );
    }
    col()
        .child(row().justify_between().child(stat("read", format::rate(s.disk_read_bps), cx)).child(stat(
            "write",
            format::rate(s.disk_write_bps),
            cx,
        )))
        .child(
            div().h(px(28.)).flex_none().child(
                AreaGraph::new(HISTORY_LEN)
                    .labeled("R", store.disk_read.iter().collect(), t.chart[2])
                    .labeled("W", store.disk_write.iter().collect(), t.chart[3])
                    .mirrored()
                    .grid(false)
                    .format(|v| format::rate(v as f64)),
            ),
        )
        .child(list)
}

fn system(store: &SysmonStore, cx: &App) -> impl IntoElement {
    let s = store.latest.as_ref().unwrap();
    let i = &s.system;
    let cores = match i.physical_cores {
        Some(p) => format!("{p}C / {}T", i.logical_cores),
        None => format!("{}T", i.logical_cores),
    };
    col()
        .gap(px(3.))
        .child(
            div()
                .text_size(cx.theme().metrics().text_md)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().text)
                .child(i.hostname.clone()),
        )
        .child(kv("OS", i.os.clone(), cx))
        .child(kv("Kernel", i.kernel.clone(), cx))
        .child(kv("Uptime", format::uptime(i.uptime), cx))
        .child(kv("CPU", cores, cx))
        .child(kv("Processes", s.process_count.to_string(), cx))
}

impl SysPanel {
    fn processes(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let s = self.store.read(cx).latest.as_ref().unwrap();
        let mut procs = s.processes.clone();
        if self.sort == ProcSort::Mem {
            procs.sort_by(|a, b| b.mem.cmp(&a.mem));
        }
        let total_mem = s.mem.total.max(1);
        let header_cell = |id: &'static str, text: &'static str, active: bool, sort: Option<ProcSort>| {
            let mut d = div()
                .id(id)
                .text_size(m.text_xs)
                .text_color(if active { t.accent } else { t.text_faint })
                .child(SharedString::from(text));
            if let Some(sort) = sort {
                d = d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    this.sort = sort;
                    cx.notify();
                }));
            }
            d
        };
        let grid_row = || div().flex().flex_row().items_center().gap(px(8.)).px(px(4.));
        let header = grid_row()
            .child(div().w(px(56.)).child(header_cell("h-pid", "PID", false, None)))
            .child(div().flex_1().child(header_cell("h-name", "NAME", false, None)))
            .child(div().w(px(110.)).child(header_cell(
                "h-cpu",
                "CPU ▾",
                self.sort == ProcSort::Cpu,
                Some(ProcSort::Cpu),
            )))
            .child(div().w(px(80.)).child(header_cell(
                "h-mem",
                "MEM ▾",
                self.sort == ProcSort::Mem,
                Some(ProcSort::Mem),
            )));
        let mut list = div().id("proc-list").flex().flex_col().flex_1().overflow_y_scroll();
        for p in procs {
            let cpu_frac = (p.cpu / 100.0).clamp(0.0, 1.0);
            list = list.child(
                grid_row()
                    .py(px(2.))
                    .rounded(m.radius_small)
                    .hover(|s| s.bg(t.surface_hover))
                    .text_size(m.text_sm)
                    .child(mono(p.pid.to_string(), cx).w(px(56.)).text_color(t.text_faint))
                    .child(div().flex_1().truncate().text_color(t.text).child(p.name))
                    .child(
                        div()
                            .w(px(110.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(mono(format!("{:>5.1}", p.cpu), cx).w(px(40.)).text_color(t.text_muted))
                            .child(div().flex_1().child(meter(
                                (cpu_frac * 4.0).min(1.0),
                                t.load_color(cpu_frac),
                                cx,
                            ))),
                    )
                    .child(mono(format::bytes(p.mem), cx).w(px(80.)).text_color(if p.mem * 10 > total_mem {
                        t.warn
                    } else {
                        t.text_muted
                    })),
            );
        }
        col().gap(px(2.)).child(header).child(list)
    }
}
