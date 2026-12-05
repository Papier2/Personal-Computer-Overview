//! The sysmon GPUI entity: latest snapshot + graph histories.
//!
//! Other modules (e.g. a future gaming overlay) can read it through
//! `cx.global::<SysmonHandle>().0`.

use gpui::{App, AppContext as _, Entity, Global};
use vantage_core::History;
use vantage_ui::Settings;

use crate::sampler::{self, Snapshot, SysmonSettings};

/// Samples kept per graph. At the default 1 s interval that's two minutes.
pub const HISTORY_LEN: usize = 120;

pub struct SysmonStore {
    pub latest: Option<Snapshot>,
    pub cpu_total: History,
    pub per_core: Vec<History>,
    pub mem_pct: History,
    pub swap_pct: History,
    pub gpu_usage: Vec<History>,
    pub gpu_mem_pct: Vec<History>,
    pub net_rx: History,
    pub net_tx: History,
    pub disk_read: History,
    pub disk_write: History,
    pub settings: SysmonSettings,
}

#[derive(Clone)]
pub struct SysmonHandle(pub Entity<SysmonStore>);
impl Global for SysmonHandle {}

impl SysmonStore {
    pub fn start(cx: &mut App) -> Entity<Self> {
        let settings: SysmonSettings =
            cx.try_global::<Settings>().map(|_| Settings::get(cx).module("sysmon")).unwrap_or_default();
        let store = cx.new(|cx| {
            let rx = sampler::spawn(settings.clone());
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
            Self::new(settings)
        });
        cx.set_global(SysmonHandle(store.clone()));
        store
    }

    fn new(settings: SysmonSettings) -> Self {
        let h = || History::new(HISTORY_LEN);
        Self {
            latest: None,
            cpu_total: h(),
            per_core: Vec::new(),
            mem_pct: h(),
            swap_pct: h(),
            gpu_usage: Vec::new(),
            gpu_mem_pct: Vec::new(),
            net_rx: h(),
            net_tx: h(),
            disk_read: h(),
            disk_write: h(),
            settings,
        }
    }

    pub fn apply(&mut self, s: Snapshot) {
        self.cpu_total.push(s.cpu.total);
        self.per_core.resize_with(s.cpu.per_core.len(), || History::new(HISTORY_LEN));
        for (h, v) in self.per_core.iter_mut().zip(&s.cpu.per_core) {
            h.push(*v);
        }
        self.mem_pct.push(pct(s.mem.used, s.mem.total));
        self.swap_pct.push(pct(s.mem.swap_used, s.mem.swap_total));
        self.gpu_usage.resize_with(s.gpus.len(), || History::new(HISTORY_LEN));
        self.gpu_mem_pct.resize_with(s.gpus.len(), || History::new(HISTORY_LEN));
        for (i, g) in s.gpus.iter().enumerate() {
            self.gpu_usage[i].push(g.usage.unwrap_or(0.0));
            self.gpu_mem_pct[i].push(match (g.mem_used, g.mem_total) {
                (Some(u), Some(t)) => pct(u, t),
                _ => 0.0,
            });
        }
        self.net_rx.push(s.net.rx_bps as f32);
        self.net_tx.push(s.net.tx_bps as f32);
        self.disk_read.push(s.disk_read_bps as f32);
        self.disk_write.push(s.disk_write_bps as f32);
        self.latest = Some(s);
    }
}

fn pct(used: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { used as f32 / total as f32 * 100.0 }
}
