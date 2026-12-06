//! Named dashboard layouts offered in settings. They're built from
//! `vantage_core::layout` types, so applying one is just replacing
//! `config.layout`. Ids of panels a module hasn't registered yet (e.g.
//! `player.library` before the music player lands) are kept in the layout and
//! simply not drawn until they exist.

use vantage_core::layout::{Density, Layout, PanelSlot};

pub struct LayoutPreset {
    /// Stable id. Never rename.
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub build: fn() -> Layout,
}

fn slots(list: &[(&str, u8, u8)]) -> Vec<PanelSlot> {
    list.iter().map(|&(id, c, r)| PanelSlot::new(id, c, r)).collect()
}

pub const PRESETS: &[LayoutPreset] = &[
    LayoutPreset {
        id: "overview",
        name: "Overview",
        description: "Everything at a glance. Half screen or second monitor.",
        build: overview,
    },
    LayoutPreset {
        id: "portrait_top",
        name: "Portrait top",
        description: "Four columns, four short rows: fits the top third of a vertical monitor.",
        build: portrait_top,
    },
    LayoutPreset {
        id: "compact",
        name: "Compact",
        description: "Two narrow columns for a small floating window.",
        build: compact,
    },
    LayoutPreset {
        id: "monitor",
        name: "Monitor",
        description: "System monitoring first: graphs, processes, disks.",
        build: monitor,
    },
    LayoutPreset {
        id: "music",
        name: "Music",
        description: "Player, library and a large visualiser.",
        build: music,
    },
    LayoutPreset {
        id: "gaming",
        name: "Gaming sidebar",
        description: "One tall column of CPU, GPU and RAM beside a game.",
        build: gaming,
    },
    LayoutPreset {
        id: "wall",
        name: "Wall",
        description: "Four columns for a dedicated full-screen monitor.",
        build: wall,
    },
];

pub fn preset(id: &str) -> Option<&'static LayoutPreset> {
    PRESETS.iter().find(|p| p.id == id)
}

fn overview() -> Layout {
    Layout {
        columns: 3,
        density: Density::Comfortable,
        panels: slots(&[
            ("sysmon.cpu", 2, 2),
            ("sysmon.memory", 1, 1),
            ("sysmon.gpu", 1, 1),
            ("player.now_playing", 2, 1),
            ("audio.spectrum", 1, 1),
            ("sysmon.network", 1, 1),
            ("sysmon.disks", 1, 1),
            ("sysmon.system", 1, 1),
            ("desktop.controls", 1, 2),
            ("sysmon.processes", 2, 2),
        ]),
    }
}

/// For a vertical (portrait) second monitor where only the top third is
/// reserved for Vantage (e.g. 1080×640 of a 1080×1920 screen): everything
/// important fits in 4 compact rows; processes are below the fold.
fn portrait_top() -> Layout {
    Layout {
        columns: 4,
        density: Density::Compact,
        panels: slots(&[
            ("sysmon.cpu", 2, 1),
            ("player.now_playing", 2, 1),
            ("sysmon.gpu", 1, 1),
            ("sysmon.memory", 1, 1),
            ("audio.spectrum", 2, 1),
            ("player.library", 2, 2),
            ("player.queue", 1, 2),
            ("sysmon.network", 1, 1),
            ("sysmon.disks", 1, 1),
            ("sysmon.processes", 4, 2),
        ]),
    }
}

fn compact() -> Layout {
    Layout {
        columns: 2,
        density: Density::Compact,
        panels: slots(&[
            ("sysmon.cpu", 2, 1),
            ("sysmon.memory", 1, 1),
            ("sysmon.network", 1, 1),
            ("player.now_playing", 2, 1),
        ]),
    }
}

fn monitor() -> Layout {
    Layout {
        columns: 3,
        density: Density::Compact,
        panels: slots(&[
            ("sysmon.cpu", 2, 2),
            ("sysmon.gpu", 1, 1),
            ("sysmon.memory", 1, 1),
            ("sysmon.network", 1, 1),
            ("sysmon.disks", 1, 1),
            ("sysmon.system", 1, 1),
            ("sysmon.sensors", 1, 1),
            ("desktop.power", 1, 1),
            ("desktop.devices", 1, 1),
            ("control.cpu", 1, 2),
            ("control.gpu", 1, 2),
            ("control.gaming", 1, 2),
            ("sysmon.processes", 3, 3),
        ]),
    }
}

fn music() -> Layout {
    Layout {
        columns: 3,
        density: Density::Comfortable,
        panels: slots(&[
            ("player.now_playing", 2, 1),
            ("sysmon.cpu", 1, 1),
            ("audio.spectrum", 2, 2),
            ("player.queue", 1, 2),
            ("audio.wave", 3, 1),
            ("player.library", 3, 2),
        ]),
    }
}

fn gaming() -> Layout {
    Layout {
        columns: 1,
        density: Density::Compact,
        panels: slots(&[
            ("desktop.gaming", 1, 2),
            ("control.gaming", 1, 2),
            ("sysmon.cpu", 1, 1),
            ("sysmon.gpu", 1, 1),
            ("control.gpu", 1, 2),
            ("sysmon.memory", 1, 1),
            ("sysmon.network", 1, 1),
            ("player.now_playing", 1, 1),
        ]),
    }
}

fn wall() -> Layout {
    Layout {
        columns: 4,
        density: Density::Comfortable,
        panels: slots(&[
            ("sysmon.cpu", 2, 2),
            ("sysmon.gpu", 1, 1),
            ("sysmon.memory", 1, 1),
            ("sysmon.network", 1, 1),
            ("sysmon.disks", 1, 1),
            ("player.now_playing", 2, 1),
            ("audio.spectrum", 2, 1),
            ("sysmon.system", 1, 1),
            ("sysmon.processes", 3, 2),
            ("player.queue", 1, 2),
            ("desktop.controls", 1, 2),
            ("audio.wave", 2, 1),
            ("sysmon.sensors", 1, 1),
            ("control.cpu", 1, 2),
            ("control.gpu", 1, 2),
            ("control.gaming", 1, 2),
        ]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn presets_are_valid() {
        let mut ids = HashSet::new();
        for p in PRESETS {
            assert!(ids.insert(p.id), "duplicate preset id {}", p.id);
            let l = (p.build)();
            let mut sanitized = l.clone();
            sanitized.sanitize();
            assert_eq!(l, sanitized, "preset {} is not already sanitized", p.id);
            let mut panel_ids = HashSet::new();
            assert!(l.panels.iter().all(|s| panel_ids.insert(s.id.clone())), "{} repeats a panel", p.id);
            // Packs without gaps on the first row at its own column count.
            let (placed, rows) = l.place(l.columns, |_| true);
            assert_eq!(placed.len(), l.panels.len());
            assert!(rows > 0);
        }
        assert!(preset("music").is_some());
        assert!(preset("nope").is_none());
    }
}
