//! Dashboard layout model.
//!
//! The dashboard is a grid of `columns` equal-width columns. Each visible
//! panel occupies `col_span` columns and `row_span` row units (a row unit is a
//! fixed height chosen by the theme's density). Panels flow left→right,
//! top→bottom in list order, so "rearranging" is just reordering the list.
//!
//! Panel ids are namespaced by module: `"sysmon.cpu"`, `"player.library"`,
//! `"audio.spectrum"`, `"desktop.controls"`. Each module registers its panels
//! (see `vantage_ui::panel`); the layout only stores ids, so unknown ids from
//! an older/newer config are kept but not rendered.

use serde::{Deserialize, Serialize};

pub const MIN_COLUMNS: u8 = 1;
pub const MAX_COLUMNS: u8 = 6;
pub const MAX_ROW_SPAN: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelSlot {
    pub id: String,
    pub col_span: u8,
    pub row_span: u8,
    #[serde(default = "yes")]
    pub visible: bool,
}

fn yes() -> bool {
    true
}

impl PanelSlot {
    pub fn new(id: impl Into<String>, col_span: u8, row_span: u8) -> Self {
        Self { id: id.into(), col_span, row_span, visible: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    /// Small floating window: tighter rows, smaller type.
    Compact,
    /// Half-screen / second monitor.
    #[default]
    Comfortable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub columns: u8,
    #[serde(default)]
    pub density: Density,
    pub panels: Vec<PanelSlot>,
}

impl Default for Layout {
    fn default() -> Self {
        Self::preset(Preset::Dashboard)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// Everything, 3 columns: fits a half-screen or second monitor.
    Dashboard,
    /// A narrow 2-column stack for a small floating window.
    Compact,
}

impl Layout {
    pub fn preset(preset: Preset) -> Self {
        match preset {
            Preset::Dashboard => Self {
                columns: 3,
                density: Density::Comfortable,
                panels: vec![
                    PanelSlot::new("sysmon.cpu", 2, 2),
                    PanelSlot::new("sysmon.memory", 1, 1),
                    PanelSlot::new("sysmon.gpu", 1, 1),
                    PanelSlot::new("sysmon.network", 1, 1),
                    PanelSlot::new("sysmon.disks", 1, 1),
                    PanelSlot::new("sysmon.system", 1, 1),
                    PanelSlot::new("player.now_playing", 2, 1),
                    PanelSlot::new("audio.spectrum", 1, 1),
                    PanelSlot::new("desktop.controls", 1, 2),
                    PanelSlot::new("sysmon.processes", 2, 2),
                ],
            },
            Preset::Compact => Self {
                columns: 2,
                density: Density::Compact,
                panels: vec![
                    PanelSlot::new("sysmon.cpu", 2, 1),
                    PanelSlot::new("sysmon.memory", 1, 1),
                    PanelSlot::new("sysmon.network", 1, 1),
                    PanelSlot::new("player.now_playing", 2, 1),
                ],
            },
        }
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.panels.iter().position(|p| p.id == id)
    }

    /// Moves the panel at `from` so it ends up at position `to`.
    pub fn move_panel(&mut self, from: usize, to: usize) {
        if from >= self.panels.len() || to >= self.panels.len() || from == to {
            return;
        }
        let slot = self.panels.remove(from);
        self.panels.insert(to, slot);
    }

    /// Cycles the width 1 → 2 → … → columns → 1.
    pub fn cycle_width(&mut self, ix: usize) {
        let cols = self.columns;
        if let Some(p) = self.panels.get_mut(ix) {
            p.col_span = if p.col_span >= cols { 1 } else { p.col_span + 1 };
        }
    }

    /// Cycles the height 1 → 2 → … → MAX_ROW_SPAN → 1.
    pub fn cycle_height(&mut self, ix: usize) {
        if let Some(p) = self.panels.get_mut(ix) {
            p.row_span = if p.row_span >= MAX_ROW_SPAN { 1 } else { p.row_span + 1 };
        }
    }

    /// Shows a panel, appending it if it isn't in the layout yet.
    pub fn show(&mut self, id: &str, default_cols: u8, default_rows: u8) {
        match self.index_of(id) {
            Some(ix) => self.panels[ix].visible = true,
            None => self.panels.push(PanelSlot::new(id, default_cols, default_rows)),
        }
    }

    pub fn hide(&mut self, ix: usize) {
        if let Some(p) = self.panels.get_mut(ix) {
            p.visible = false;
        }
    }

    /// Clamps values from a hand-edited config into a sane range.
    pub fn sanitize(&mut self) {
        self.columns = self.columns.clamp(MIN_COLUMNS, MAX_COLUMNS);
        for p in &mut self.panels {
            p.col_span = p.col_span.clamp(1, self.columns);
            p.row_span = p.row_span.clamp(1, MAX_ROW_SPAN);
        }
    }
}

/// Where one panel lands on the grid (0-based cells).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Index into `Layout::panels`.
    pub ix: usize,
    pub col: u8,
    pub row: u16,
    pub cols: u8,
    pub rows: u8,
}

impl Layout {
    /// Packs visible panels (filtered by `is_known`) onto a grid of `columns`
    /// columns, first-fit in list order, filling gaps where a later panel fits
    /// ("dense" packing). Returns placements and the total number of rows.
    ///
    /// `columns` may be smaller than `self.columns` when the window is narrow;
    /// spans are clamped to it so the layout reflows instead of overflowing.
    pub fn place(&self, columns: u8, is_known: impl Fn(&str) -> bool) -> (Vec<Placement>, u16) {
        let columns = columns.max(1) as usize;
        let mut occupied: Vec<Vec<bool>> = Vec::new();
        let mut out = Vec::new();
        let mut total_rows = 0u16;
        for (ix, slot) in self.panels.iter().enumerate() {
            if !slot.visible || !is_known(&slot.id) {
                continue;
            }
            let w = (slot.col_span as usize).clamp(1, columns);
            let h = (slot.row_span as usize).max(1);
            let mut row = 0usize;
            let (col, row) = loop {
                while occupied.len() < row + h {
                    occupied.push(vec![false; columns]);
                }
                let fit = (0..=columns - w)
                    .find(|&c| (row..row + h).all(|r| (c..c + w).all(|cc| !occupied[r][cc])));
                if let Some(c) = fit {
                    break (c, row);
                }
                row += 1;
            };
            for r in row..row + h {
                for c in col..col + w {
                    occupied[r][c] = true;
                }
            }
            total_rows = total_rows.max((row + h) as u16);
            out.push(Placement { ix, col: col as u8, row: row as u16, cols: w as u8, rows: h as u8 });
        }
        (out, total_rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_packing() {
        let l = Layout {
            columns: 3,
            density: Density::Comfortable,
            panels: vec![
                PanelSlot::new("a", 2, 2),
                PanelSlot::new("b", 1, 1),
                PanelSlot::new("c", 1, 1),
                PanelSlot::new("d", 3, 1),
            ],
        };
        let (p, rows) = l.place(3, |_| true);
        assert_eq!((p[0].col, p[0].row), (0, 0));
        assert_eq!((p[1].col, p[1].row), (2, 0));
        assert_eq!((p[2].col, p[2].row), (2, 1)); // fills the gap beside "a"
        assert_eq!((p[3].col, p[3].row), (0, 2));
        assert_eq!(rows, 3);
        // Narrow window: reflow to one column.
        let (p, rows) = l.place(1, |id| id != "b");
        assert_eq!(p.len(), 3);
        assert!(p.iter().all(|p| p.cols == 1 && p.col == 0));
        assert_eq!(rows, 4);
    }

    #[test]
    fn move_and_cycle() {
        let mut l = Layout::preset(Preset::Compact);
        let first = l.panels[0].id.clone();
        l.move_panel(0, 2);
        assert_eq!(l.panels[2].id, first);
        l.cycle_width(2); // 2 -> 1 (columns = 2)
        assert_eq!(l.panels[2].col_span, 1);
        l.cycle_height(2);
        assert_eq!(l.panels[2].row_span, 2);
    }

    #[test]
    fn sanitize_clamps() {
        let mut l = Layout::default();
        l.columns = 99;
        l.panels[0].col_span = 50;
        l.sanitize();
        assert_eq!(l.columns, MAX_COLUMNS);
        assert_eq!(l.panels[0].col_span, MAX_COLUMNS);
    }
}
