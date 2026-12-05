//! The process table (btop's process box): virtualised list, sort by any
//! column, type-to-filter, "mine only", and terminate / kill / renice for the
//! user's own processes. Other users' processes are shown read-only.

use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, ParentElement, Render,
    ScrollStrategy, SharedString, Styled, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use vantage_core::format;
use vantage_ui::ActiveTheme;
use vantage_ui::widgets::{label, meter, mono, unavailable};

use crate::panels::{Measured, col, row};
use crate::procctl::{self, Action};
use crate::sampler::ProcSnap;
use crate::store::SysmonStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Pid,
    Name,
    User,
    Cpu,
    Mem,
}

/// Sorts and filters `procs`, returning indices into it. GUI-free for tests.
pub fn arrange(procs: &[ProcSnap], filter: &str, mine_only: bool, key: SortKey, desc: bool) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    let mut ix: Vec<usize> = procs
        .iter()
        .enumerate()
        .filter(|(_, p)| !mine_only || p.own)
        .filter(|(_, p)| {
            needle.is_empty()
                || p.name.to_lowercase().contains(&needle)
                || p.cmd.to_lowercase().contains(&needle)
                || p.user.to_lowercase() == needle
                || p.pid.to_string() == needle
        })
        .map(|(i, _)| i)
        .collect();
    ix.sort_by(|&a, &b| {
        let (pa, pb) = (&procs[a], &procs[b]);
        let o = match key {
            SortKey::Pid => pa.pid.cmp(&pb.pid),
            SortKey::Name => pa.name.to_lowercase().cmp(&pb.name.to_lowercase()),
            SortKey::User => pa.user.cmp(&pb.user),
            SortKey::Cpu => pa.cpu.total_cmp(&pb.cpu).then(pa.mem.cmp(&pb.mem)),
            SortKey::Mem => pa.mem.cmp(&pb.mem),
        };
        let o = if desc { o.reverse() } else { o };
        o.then(pa.pid.cmp(&pb.pid))
    });
    ix
}

const ROW_H: f32 = 20.0;
/// Clicking Kill arms it; a second click within this window confirms.
const CONFIRM_WINDOW: Duration = Duration::from_secs(4);

pub struct ProcessPanel {
    store: Entity<SysmonStore>,
    size: Measured,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    filter: String,
    mine_only: bool,
    sort: SortKey,
    desc: bool,
    selected: Option<u32>,
    /// pid + when the kill button was armed.
    kill_armed: Option<(u32, Instant)>,
    /// Last action result: (text, is_error, when).
    message: Option<(String, bool, Instant)>,
    /// Display order frozen per snapshot so rows don't jump under the cursor.
    order: Vec<usize>,
    order_dirty: bool,
}

impl Focusable for ProcessPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ProcessPanel {
    pub fn new(store: Entity<SysmonStore>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            this.order_dirty = true;
            cx.notify();
        })
        .detach();
        Self {
            store,
            size: Measured::default(),
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            filter: String::new(),
            mine_only: false,
            sort: SortKey::Cpu,
            desc: true,
            selected: None,
            kill_armed: None,
            message: None,
            order: Vec::new(),
            order_dirty: true,
        }
    }

    fn rearrange(&mut self, cx: &App) {
        let store = self.store.read(cx);
        if let Some(s) = &store.latest {
            self.order = arrange(&s.processes, &self.filter, self.mine_only, self.sort, self.desc);
        }
        self.order_dirty = false;
    }

    fn set_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        if self.sort == key {
            self.desc = !self.desc;
        } else {
            self.sort = key;
            // Numbers read best largest-first, text A→Z.
            self.desc = matches!(key, SortKey::Cpu | SortKey::Mem);
        }
        self.order_dirty = true;
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        match k.key.as_str() {
            "backspace" => {
                self.filter.pop();
            }
            "escape" => {
                if self.filter.is_empty() {
                    self.selected = None;
                }
                self.filter.clear();
            }
            "up" | "down" => {
                self.move_selection(if k.key == "up" { -1 } else { 1 }, cx);
                cx.stop_propagation();
                return;
            }
            "delete" => {
                if let Some(pid) = self.selected {
                    self.act(pid, Action::Terminate, cx);
                }
                return;
            }
            _ => match &k.key_char {
                Some(ch) if !ch.chars().any(char::is_control) && self.filter.len() < 64 => {
                    self.filter.push_str(ch);
                }
                _ => return,
            },
        }
        self.order_dirty = true;
        cx.stop_propagation();
        cx.notify();
    }

    fn move_selection(&mut self, delta: i32, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(s) = &store.latest else { return };
        if self.order.is_empty() {
            return;
        }
        let cur = self.selected.and_then(|pid| self.order.iter().position(|&i| s.processes[i].pid == pid));
        let next = match cur {
            Some(c) => (c as i32 + delta).clamp(0, self.order.len() as i32 - 1) as usize,
            None => 0,
        };
        self.selected = Some(s.processes[self.order[next]].pid);
        self.kill_armed = None;
        self.scroll.scroll_to_item(next, ScrollStrategy::Center);
        cx.notify();
    }

    fn act(&mut self, pid: u32, action: Action, cx: &mut Context<Self>) {
        let nice = self
            .store
            .read(cx)
            .latest
            .as_ref()
            .and_then(|s| s.processes.iter().find(|p| p.pid == pid))
            .and_then(|p| p.nice);
        let msg = match procctl::apply(pid, action, nice) {
            Ok(()) => (format!("{action}: sent to {pid}"), false),
            Err(e) => (format!("Can't {action} {pid}: {e}"), true),
        };
        if !msg.1 && matches!(action, Action::Kill | Action::Terminate) {
            self.selected = None;
        }
        self.kill_armed = None;
        self.message = Some((msg.0, msg.1, Instant::now()));
        cx.notify();
    }
}

impl Render for ProcessPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Tell the sampler a process table is on screen.
        self.store.read(cx).demand.touch_processes();
        let ready = self.store.read(cx).latest.as_ref().is_some_and(|s| !s.processes.is_empty());
        if !ready {
            return div()
                .relative()
                .size_full()
                .child(self.size.probe())
                .child(unavailable("Reading processes…", cx))
                .into_any_element();
        }
        if self.order_dirty {
            self.rearrange(cx);
        }
        let w = self.size.w();
        let t = cx.theme().clone();
        let m = t.metrics();
        let focused = self.focus.is_focused(window);
        let show_user = w > 460.;
        let show_threads = w > 620.;

        let (count, threads, total_mem) = {
            let s = self.store.read(cx).latest.as_ref().unwrap();
            (s.process_count, s.thread_count, s.mem.total.max(1))
        };

        // -------- toolbar: filter box, mine toggle, counts
        let filter_text: SharedString = if self.filter.is_empty() {
            if focused { "type to filter…".into() } else { "filter".into() }
        } else {
            self.filter.clone().into()
        };
        let filter_box = div()
            .id("proc-filter")
            .flex_1()
            .min_w(px(80.))
            .max_w(px(260.))
            .h(px(20.))
            .px(px(6.))
            .flex()
            .items_center()
            .rounded(m.radius_small)
            .border_1()
            .border_color(if focused { t.accent.opacity(0.6) } else { t.border })
            .bg(t.surface_hover.opacity(0.4))
            .text_size(m.text_sm)
            .text_color(if self.filter.is_empty() { t.text_faint } else { t.text })
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus);
                cx.notify();
            }))
            .child(filter_text)
            .when(focused, |d| d.child(div().w(px(1.)).h(px(12.)).ml(px(1.)).bg(t.accent)));
        let mine = div()
            .id("proc-mine")
            .px(px(6.))
            .py(px(1.))
            .rounded(m.radius_small)
            .text_size(m.text_xs)
            .cursor_pointer()
            .bg(if self.mine_only { t.accent.opacity(0.18) } else { t.surface_hover.opacity(0.5) })
            .text_color(if self.mine_only { t.accent } else { t.text_muted })
            .child("mine")
            .on_click(cx.listener(|this, _, _, cx| {
                this.mine_only = !this.mine_only;
                this.order_dirty = true;
                cx.notify();
            }));
        let counts = if w > 380. {
            format!("{} shown · {count} procs · {threads} thr", self.order.len())
        } else {
            format!("{}/{count}", self.order.len())
        };
        let toolbar = row().child(filter_box).child(mine).child(div().flex_1()).child(label(counts, cx));

        // -------- header
        let arrow = |k: SortKey| if self.sort == k { if self.desc { " ▾" } else { " ▴" } } else { "" };
        let head_cell = |id: &'static str, text: String, key: SortKey, cx: &mut Context<Self>| {
            div()
                .id(id)
                .text_size(m.text_xs)
                .whitespace_nowrap()
                .cursor_pointer()
                .text_color(if self.sort == key { t.accent } else { t.text_faint })
                .hover(|s| s.text_color(t.text_muted))
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| this.set_sort(key, cx)))
        };
        let grid_row = || div().flex().flex_row().items_center().gap(px(8.)).px(px(4.));
        let mut header = grid_row()
            .child(div().w(px(56.)).child(head_cell(
                "h-pid",
                format!("PID{}", arrow(SortKey::Pid)),
                SortKey::Pid,
                cx,
            )))
            .child(div().flex_1().child(head_cell(
                "h-name",
                format!("NAME{}", arrow(SortKey::Name)),
                SortKey::Name,
                cx,
            )));
        if show_user {
            header = header.child(div().w(px(76.)).child(head_cell(
                "h-user",
                format!("USER{}", arrow(SortKey::User)),
                SortKey::User,
                cx,
            )));
        }
        if show_threads {
            header = header.child(div().w(px(28.)).child(label("THR", cx)));
        }
        header = header
            .child(div().w(px(110.)).child(head_cell(
                "h-cpu",
                format!("CPU{}", arrow(SortKey::Cpu)),
                SortKey::Cpu,
                cx,
            )))
            .child(div().w(px(72.)).child(head_cell(
                "h-mem",
                format!("MEM{}", arrow(SortKey::Mem)),
                SortKey::Mem,
                cx,
            )));

        // -------- virtualised rows
        let order = self.order.clone();
        let selected = self.selected;
        let list = uniform_list(
            "proc-list",
            order.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let t = cx.theme().clone();
                let m = t.metrics();
                let store = this.store.read(cx);
                let Some(s) = &store.latest else { return Vec::new() };
                range
                    .filter_map(|i| s.processes.get(*order.get(i)?))
                    .map(|p| {
                        let pid = p.pid;
                        let cpu_frac = (p.cpu / 100.0).clamp(0.0, 1.0);
                        let is_sel = selected == Some(pid);
                        let dim = if p.own { t.text } else { t.text_muted };
                        let mut r = div()
                            .id(("proc", pid as usize))
                            .h(px(ROW_H))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .px(px(4.))
                            .rounded(m.radius_small)
                            .cursor_pointer()
                            .text_size(m.text_sm)
                            .when(is_sel, |d| d.bg(t.accent.opacity(0.16)))
                            .hover(|s| s.bg(t.surface_hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.selected = if this.selected == Some(pid) { None } else { Some(pid) };
                                this.kill_armed = None;
                                window.focus(&this.focus);
                                cx.notify();
                            }))
                            .child(mono(pid.to_string(), cx).w(px(56.)).text_color(t.text_faint))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .gap(px(4.))
                                    .child(div().truncate().text_color(dim).child(p.name.clone()))
                                    .when(p.state == 'Z' || p.state == 'D' || p.state == 'T', |d| {
                                        d.child(
                                            mono(p.state.to_string(), cx)
                                                .text_size(m.text_xs)
                                                .text_color(if p.state == 'Z' { t.bad } else { t.warn }),
                                        )
                                    }),
                            );
                        if show_user {
                            r = r.child(
                                div().w(px(76.)).truncate().text_color(t.text_faint).child(p.user.clone()),
                            );
                        }
                        if show_threads {
                            r = r.child(mono(p.threads.to_string(), cx).w(px(28.)).text_color(t.text_faint));
                        }
                        r.child(
                            div()
                                .w(px(110.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    mono(format!("{:>5.1}", p.cpu), cx).w(px(40.)).text_color(t.text_muted),
                                )
                                .child(div().flex_1().child(meter(
                                    (cpu_frac * 4.0).min(1.0),
                                    t.load_color(cpu_frac),
                                    cx,
                                ))),
                        )
                        .child(
                            mono(format::bytes(p.mem), cx).w(px(72.)).text_color(if p.mem * 10 > total_mem {
                                t.warn
                            } else {
                                t.text_muted
                            }),
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(self.scroll.clone())
        .flex_1();

        let mut c = col().gap(px(4.)).child(toolbar).child(header).child(list);
        if let Some(detail) = self.detail(cx) {
            c = c.child(detail);
        }
        if let Some((text, err, at)) = &self.message
            && at.elapsed() < Duration::from_secs(6)
        {
            c = c.child(
                div().text_size(m.text_xs).text_color(if *err { t.bad } else { t.good }).child(text.clone()),
            );
        }
        div()
            .id("proc-panel")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.size.probe())
            .child(c)
            .into_any_element()
    }
}

impl ProcessPanel {
    /// Detail strip + actions for the selected process.
    fn detail(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let pid = self.selected?;
        let p = {
            let s = self.store.read(cx).latest.as_ref()?;
            match s.processes.iter().find(|p| p.pid == pid) {
                Some(p) => p.clone(),
                None => {
                    // Exited, or dropped out of the top-N list.
                    self.selected = None;
                    return None;
                }
            }
        };
        let t = cx.theme().clone();
        let m = t.metrics();
        if self.kill_armed.is_some_and(|(k, at)| k != pid || at.elapsed() > CONFIRM_WINDOW) {
            self.kill_armed = None;
        }
        let armed = self.kill_armed.is_some();

        let button = |id: &'static str, text: String, color: gpui::Hsla, enabled: bool| {
            div()
                .id(id)
                .px(px(8.))
                .py(px(2.))
                .rounded(m.radius_small)
                .text_size(m.text_xs)
                .whitespace_nowrap()
                .bg(color.opacity(if enabled { 0.16 } else { 0.06 }))
                .text_color(if enabled { color } else { t.text_faint })
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(color.opacity(0.28))))
                .child(text)
        };

        let mut facts = vec![
            format!("{} · pid {}", p.name, p.pid),
            format!("user {}", p.user),
            format!("state {}", p.state),
            format!("{} thr", p.threads),
        ];
        if let Some(n) = p.nice {
            facts.push(format!("nice {n}"));
        }
        if let Some(pp) = p.parent {
            facts.push(format!("ppid {pp}"));
        }
        facts.push(format!("up {}", format::uptime(p.run_time)));

        let mut actions = row();
        if p.own {
            let nice = p.nice.unwrap_or(0);
            actions = actions
                .child(
                    button("act-term", "Terminate".into(), t.warn, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.act(pid, Action::Terminate, cx))),
                )
                .child(
                    button(
                        "act-kill",
                        if armed { "Confirm kill".into() } else { "Kill".into() },
                        t.bad,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.kill_armed.is_some() {
                            this.act(pid, Action::Kill, cx);
                        } else {
                            this.kill_armed = Some((pid, Instant::now()));
                            cx.notify();
                        }
                    })),
                )
                .child(
                    button("act-nice", format!("Nicer ({})", (nice + 5).min(19)), t.info, nice < 19)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if nice < 19 {
                                this.act(pid, Action::Renice((nice + 5).min(19)), cx)
                            }
                        })),
                );
        } else {
            actions = actions.child(label(format!("Owned by {}: read-only (no root)", p.user), cx));
        }

        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(3.))
                .p(px(6.))
                .rounded(m.radius_small)
                .bg(t.surface_hover.opacity(0.45))
                .child(label(facts.join("  ·  "), cx).text_color(t.text_muted))
                .when(!p.cmd.is_empty(), |d| {
                    d.child(mono(p.cmd.clone(), cx).text_size(m.text_xs).text_color(t.text_faint).truncate())
                })
                .child(actions),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, name: &str, user: &str, own: bool, cpu: f32, mem: u64) -> ProcSnap {
        ProcSnap { pid, name: name.into(), user: user.into(), own, cpu, mem, ..Default::default() }
    }

    #[test]
    fn arranges() {
        let procs = vec![
            p(10, "firefox", "eric", true, 12.0, 900),
            p(2, "systemd", "root", false, 0.1, 50),
            p(33, "Xwayland", "eric", true, 3.0, 300),
        ];
        assert_eq!(arrange(&procs, "", false, SortKey::Cpu, true), vec![0, 2, 1]);
        assert_eq!(arrange(&procs, "", false, SortKey::Pid, false), vec![1, 0, 2]);
        assert_eq!(arrange(&procs, "", false, SortKey::Name, false), vec![0, 1, 2]);
        assert_eq!(arrange(&procs, "", true, SortKey::Mem, true), vec![0, 2]);
        assert_eq!(arrange(&procs, "FIRE", false, SortKey::Cpu, true), vec![0]);
        assert_eq!(arrange(&procs, "root", false, SortKey::Cpu, true), vec![1]);
        assert_eq!(arrange(&procs, "33", false, SortKey::Cpu, true), vec![2]);
    }
}
