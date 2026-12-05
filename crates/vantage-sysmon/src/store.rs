//! The sysmon GPUI entity: latest snapshot + graph histories.
//!
//! Other modules (e.g. a future gaming overlay) can read it through
//! `cx.global::<SysmonHandle>().0`.

use std::collections::HashMap;

use gpui::{App, AppContext as _, Entity, Global};
use vantage_core::History;
use vantage_ui::Settings;

use crate::sampler::{self, Demand, Snapshot, SysmonSettings};

/// Samples kept per graph. At the default 1 s interval that's two minutes.
pub const HISTORY_LEN: usize = 120;

/// Read/write byte-rate histories for one device or interface.
#[derive(Debug, Clone)]
pub struct IoHistory {
    pub read: History,
    pub write: History,
    /// Ticks since this key was last present; pruned when stale.
    missing: u32,
}

impl IoHistory {
    fn new() -> Self {
        Self { read: History::new(HISTORY_LEN), write: History::new(HISTORY_LEN), missing: 0 }
    }
}

/// Usage + VRAM% histories for one GPU.
#[derive(Debug, Clone)]
pub struct GpuHistory {
    pub usage: History,
    pub mem_pct: History,
}

pub struct SysmonStore {
    pub latest: Option<Snapshot>,
    pub cpu_total: History,
    pub cpu_temp: History,
    pub per_core: Vec<History>,
    pub mem_pct: History,
    pub swap_pct: History,
    /// Keyed by `GpuSnap::id`.
    pub gpus: HashMap<String, GpuHistory>,
    pub net_rx: History,
    pub net_tx: History,
    /// Keyed by interface name; `read` = received, `write` = sent.
    pub ifaces: HashMap<String, IoHistory>,
    pub disk_read: History,
    pub disk_write: History,
    /// Keyed by device name.
    pub disk_io: HashMap<String, IoHistory>,
    pub settings: SysmonSettings,
    pub demand: Demand,
}

#[derive(Clone)]
pub struct SysmonHandle(pub Entity<SysmonStore>);
impl Global for SysmonHandle {}

impl SysmonStore {
    pub fn start(cx: &mut App) -> Entity<Self> {
        let settings: SysmonSettings =
            cx.try_global::<Settings>().map(|_| Settings::get(cx).module("sysmon")).unwrap_or_default();
        let demand = Demand::default();
        let store = cx.new(|cx| {
            let rx = sampler::spawn(settings.clone(), demand.clone());
            cx.spawn(async move |this, cx| {
                while let Ok(snap) = rx.recv_async().await {
                    if this
                        .update(cx, |s: &mut SysmonStore, cx| {
                            s.apply(snap);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            Self::new(settings, demand)
        });
        cx.set_global(SysmonHandle(store.clone()));
        store
    }

    pub fn new(settings: SysmonSettings, demand: Demand) -> Self {
        let h = || History::new(HISTORY_LEN);
        Self {
            latest: None,
            cpu_total: h(),
            cpu_temp: h(),
            per_core: Vec::new(),
            mem_pct: h(),
            swap_pct: h(),
            gpus: HashMap::new(),
            net_rx: h(),
            net_tx: h(),
            ifaces: HashMap::new(),
            disk_read: h(),
            disk_write: h(),
            disk_io: HashMap::new(),
            settings,
            demand,
        }
    }

    pub fn apply(&mut self, mut s: Snapshot) {
        self.cpu_total.push(s.cpu.total);
        if let Some(t) = s.cpu.temp_c {
            self.cpu_temp.push(t);
        }
        self.per_core.resize_with(s.cpu.per_core.len(), || History::new(HISTORY_LEN));
        for (h, v) in self.per_core.iter_mut().zip(&s.cpu.per_core) {
            h.push(*v);
        }
        self.mem_pct.push(pct(s.mem.used, s.mem.total));
        self.swap_pct.push(pct(s.mem.swap_used, s.mem.swap_total));

        for g in &s.gpus {
            let h = self.gpus.entry(g.id.clone()).or_insert_with(|| GpuHistory {
                usage: History::new(HISTORY_LEN),
                mem_pct: History::new(HISTORY_LEN),
            });
            h.usage.push(g.usage.unwrap_or(0.0));
            h.mem_pct.push(match (g.mem_used, g.mem_total) {
                (Some(u), Some(t)) => pct(u, t),
                _ => 0.0,
            });
        }

        self.net_rx.push(s.net.rx_bps as f32);
        self.net_tx.push(s.net.tx_bps as f32);
        update_io(&mut self.ifaces, s.net.interfaces.iter().map(|i| (&i.name, i.rx_bps, i.tx_bps)));

        self.disk_read.push(s.disk_read_bps as f32);
        self.disk_write.push(s.disk_write_bps as f32);
        update_io(&mut self.disk_io, s.disks.iter().map(|d| (&d.name, d.read_bps, d.write_bps)));

        // Keep the last process list while scans are paused so the panel
        // doesn't flash empty when it comes back into view.
        if !s.processes_sampled
            && let Some(prev) = self.latest.as_mut()
        {
            s.processes = std::mem::take(&mut prev.processes);
            if s.process_count == 0 {
                s.process_count = prev.process_count;
                s.thread_count = prev.thread_count;
            }
        }
        self.latest = Some(s);
    }

    pub fn gpu(&self, id: &str) -> Option<&GpuHistory> {
        self.gpus.get(id)
    }
}

/// Pushes one sample per key; keys absent for a whole history window (an
/// unplugged USB drive, a VPN that went down) are dropped.
fn update_io<'a>(map: &mut HashMap<String, IoHistory>, items: impl Iterator<Item = (&'a String, f64, f64)>) {
    for h in map.values_mut() {
        h.missing += 1;
    }
    for (name, r, w) in items {
        let h = map.entry(name.clone()).or_insert_with(IoHistory::new);
        h.read.push(r as f32);
        h.write.push(w as f32);
        h.missing = 0;
    }
    map.retain(|_, h| h.missing < HISTORY_LEN as u32);
}

fn pct(used: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { used as f32 / total as f32 * 100.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::{DiskSnap, IfaceSnap, ProcSnap};

    fn snap() -> Snapshot {
        let mut s = Snapshot::default();
        s.cpu.per_core = vec![10.0, 20.0];
        s.mem.total = 100;
        s.mem.used = 25;
        s.net.interfaces =
            vec![IfaceSnap { name: "eth0".into(), rx_bps: 5.0, tx_bps: 1.0, ..Default::default() }];
        s.disks = vec![DiskSnap { name: "/dev/sda".into(), read_bps: 7.0, ..Default::default() }];
        s
    }

    #[test]
    fn keeps_per_key_histories() {
        let mut st = SysmonStore::new(SysmonSettings::default(), Demand::default());
        st.apply(snap());
        st.apply(snap());
        assert_eq!(st.per_core.len(), 2);
        assert_eq!(st.mem_pct.latest(), Some(25.0));
        assert_eq!(st.ifaces["eth0"].read.len(), 2);
        assert_eq!(st.disk_io["/dev/sda"].read.latest(), Some(7.0));
    }

    #[test]
    fn prunes_vanished_devices() {
        let mut st = SysmonStore::new(SysmonSettings::default(), Demand::default());
        st.apply(snap());
        let mut gone = snap();
        gone.disks.clear();
        for _ in 0..HISTORY_LEN {
            st.apply(gone.clone());
        }
        assert!(!st.disk_io.contains_key("/dev/sda"));
        assert!(st.ifaces.contains_key("eth0"));
    }

    #[test]
    fn keeps_process_list_while_paused() {
        let mut st = SysmonStore::new(SysmonSettings::default(), Demand::default());
        let mut s = snap();
        s.processes = vec![ProcSnap { pid: 42, ..Default::default() }];
        s.processes_sampled = true;
        s.process_count = 1;
        st.apply(s);
        st.apply(snap());
        let l = st.latest.as_ref().unwrap();
        assert_eq!(l.processes.len(), 1);
        assert_eq!(l.process_count, 1);
    }
}
