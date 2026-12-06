//! The main dashboard: a slim toolbar over a dense, reflowing grid of panel
//! cards. Layout lives in `Settings` (persisted); this view only renders it
//! and turns user gestures into layout edits:
//!
//! * edit mode (grip button): drag a card's header onto another card to
//!   reorder, drag the bottom-right corner to resize (snaps to grid cells),
//!   `×` hides, `+` adds hidden/unused panels back;
//! * double-click a header (or its focus button) to expand that one panel to
//!   the whole window, and again to go back;
//! * the window width picks compact/roomy density when "Auto" is on.

use std::collections::HashMap;

use gpui::{
    AnyView, App, ClickEvent, Context, CursorStyle, DragMoveEvent, FontWeight, IntoElement, MouseButton,
    ParentElement, Pixels, Point, Render, SharedString, Stateful, Styled, Window, div, prelude::*, px,
};
use vantage_core::config::{ThemeMode, ViewMode};
use vantage_core::layout::{Density, MAX_ROW_SPAN};
use vantage_ui::prefs::AUTO_COMPACT_BELOW;
use vantage_ui::settings_sheet::settings_sheet;
use vantage_ui::widgets::{icon_button, tooltip};
use vantage_ui::{ActiveTheme, Icon, PanelDescriptor, PanelRegistry, Settings, UiPrefs, theme};

/// Minimum comfortable card width; narrower windows reflow to fewer columns.
/// Panel opened by the toolbar's library button.
const LIBRARY_PANEL: &str = "player.library";

const MIN_COLUMN_WIDTH: f32 = 230.0;

/// Slim title/tool bar: (bar height, icon size) per density.
fn toolbar_metrics(density: Density) -> (f32, f32) {
    match density {
        Density::Compact => (24.0, 12.0),
        Density::Comfortable => (28.0, 13.0),
    }
}

/// Below this window width the toolbar drops the app name (the dot stays).
const TOOLBAR_NAME_MIN_WIDTH: f32 = 340.0;

pub struct Dashboard {
    views: HashMap<SharedString, AnyView>,
    editing: bool,
    add_menu: bool,
    settings_open: bool,
    /// Panel shown alone, filling the window.
    focused: Option<SharedString>,
}

/// Payload while dragging a card by its header.
#[derive(Clone)]
struct DraggedPanel {
    ix: usize,
    title: SharedString,
}

impl Render for DraggedPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(t.surface_raised)
            .border_1()
            .border_color(t.accent)
            .text_color(t.text)
            .text_size(t.metrics().text_sm)
            .shadow_lg()
            .child(self.title.clone())
    }
}

/// Payload while dragging a card's resize corner. `col`/`row` are the card's
/// top-left cell when the drag started.
#[derive(Clone)]
struct ResizeDrag {
    ix: usize,
    col: u8,
    row: u16,
}

impl Render for ResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div() // The card itself is the preview: it resizes live.
    }
}

/// Converts a pointer offset from a card's top-left corner into a span,
/// snapping once the pointer is halfway into the next cell.
fn span_for(offset: f32, cell: f32, gap: f32, max: u8) -> u8 {
    if cell <= 0.0 {
        return 1;
    }
    let span = ((offset + gap) / (cell + gap) + 0.5).floor();
    (span.max(1.0) as u8).min(max.max(1))
}

/// Picks the density for a window width when auto density is on.
fn auto_density(width: f32, cx: &mut App) {
    if !UiPrefs::get(cx).auto_density {
        return;
    }
    let want = if width < AUTO_COMPACT_BELOW { Density::Compact } else { Density::Comfortable };
    if Settings::get(cx).layout.density != want {
        Settings::update_unsaved(cx, |c| c.layout.density = want);
        theme::apply(cx);
    }
}

impl Dashboard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_bounds(window, |_, window, cx| {
            let b = window.bounds().size;
            Settings::update_unsaved(cx, |c| {
                c.window.width = f32::from(b.width);
                c.window.height = f32::from(b.height);
            });
            auto_density(f32::from(window.viewport_size().width), cx);
        })
        .detach();
        auto_density(f32::from(window.viewport_size().width), cx);
        Self { views: HashMap::new(), editing: false, add_menu: false, settings_open: false, focused: None }
    }

    fn view_for(&mut self, id: &str, window: &mut Window, cx: &mut App) -> Option<AnyView> {
        if let Some(v) = self.views.get(id) {
            return Some(v.clone());
        }
        let desc = PanelRegistry::get(cx, id)?;
        let view = (desc.build)(window, cx);
        self.views.insert(desc.id.clone(), view.clone());
        Some(view)
    }

    /// Slim bar: app dot/name (or the focused panel) on the left, icon
    /// buttons on the right. Mouse-down on empty space moves the window and a
    /// double-click maximizes; every button stops mouse-down propagation
    /// (`icon_button` does) so clicks still land.
    fn toolbar(&self, window_width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let (bar_h, icon) = toolbar_metrics(t.density);
        let editing = self.editing;
        let accent = t.accent;
        let tb = move |id: &'static str, ic: Icon, tip: &'static str, cx: &mut Context<Self>| {
            icon_button(id, ic, px(icon), cx).tooltip(tooltip(tip))
        };
        let active = |b: Stateful<gpui::Div>, on: bool| if on { b.bg(accent.opacity(0.2)) } else { b };
        let focused_title =
            self.focused.clone().map(|id| PanelRegistry::get(cx, &id).map(|p| p.title).unwrap_or_default());
        let show_name = window_width >= TOOLBAR_NAME_MIN_WIDTH;

        div()
            .id("toolbar")
            .flex()
            .flex_none()
            .items_center()
            .h(px(bar_h))
            .px(m.gap)
            .gap(px(1.))
            .on_mouse_down(MouseButton::Left, |e, window, _| {
                if e.click_count >= 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
            .child(div().flex_none().size(px(6.)).rounded_full().bg(t.accent).mr(px(5.)))
            .when(show_name, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(m.text_xs)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_faint)
                        .whitespace_nowrap()
                        .child("Vantage"),
                )
            })
            .when_some(focused_title, |d, title| {
                d.child(
                    div()
                        .min_w_0()
                        .text_size(m.text_xs)
                        .text_color(t.text_muted)
                        .ml(px(4.))
                        .truncate()
                        .child(if show_name { format!("/ {title}") } else { title.to_string() }),
                )
            })
            .child(div().flex_1())
            .when(editing, |d| {
                d.child(active(tb("tb-add", Icon::Plus, "Add panel", cx), self.add_menu).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.add_menu = !this.add_menu;
                        cx.notify();
                    }),
                ))
            })
            .child({
                // One click to the music library: opens it full-window (focus
                // mode) even if it isn't part of the current layout.
                let lib_open = self.focused.as_ref().is_some_and(|f| f.as_ref() == LIBRARY_PANEL);
                active(tb("tb-library", Icon::Music, "Music library", cx), lib_open).on_click(cx.listener(
                    |this, _, _, cx| {
                        if this.focused.as_ref().is_some_and(|f| f.as_ref() == LIBRARY_PANEL) {
                            this.focused = None;
                        } else if PanelRegistry::get(cx, LIBRARY_PANEL).is_some() {
                            Settings::update(cx, |c| {
                                if c.layout.index_of(LIBRARY_PANEL).is_none() {
                                    let mut slot = vantage_core::layout::PanelSlot::new(LIBRARY_PANEL, 2, 2);
                                    slot.visible = false;
                                    c.layout.panels.push(slot);
                                }
                            });
                            this.focused = Some(LIBRARY_PANEL.into());
                            this.editing = false;
                            this.add_menu = false;
                        }
                        cx.notify();
                    },
                ))
            })
            .child(
                tb(
                    "tb-theme",
                    if t.mode == ThemeMode::Dark { Icon::Sun } else { Icon::Moon },
                    "Light / dark",
                    cx,
                )
                .on_click(|_, _, cx| {
                    Settings::update(cx, |c| {
                        c.appearance.theme = match c.appearance.theme {
                            ThemeMode::Dark => ThemeMode::Light,
                            ThemeMode::Light => ThemeMode::Dark,
                        }
                    });
                    theme::apply(cx);
                }),
            )
            .child(
                active(tb("tb-settings", Icon::Settings, "Appearance & layout", cx), self.settings_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_open = !this.settings_open;
                        this.add_menu = false;
                        cx.notify();
                    })),
            )
            .child(active(tb("tb-edit", Icon::Grip, "Edit layout", cx), editing).on_click(cx.listener(
                |this, _, _, cx| {
                    this.editing = !this.editing;
                    this.add_menu = false;
                    this.focused = None;
                    cx.notify();
                },
            )))
            .child(
                tb("tb-mini", Icon::Minimize, "Mini-player", cx)
                    .on_click(|_, window, cx| crate::windows::switch_to(ViewMode::Mini, window, cx)),
            )
    }

    fn add_menu(&self, max_h: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let layout = Settings::get(cx).layout.clone();
        let mut hidden: Vec<_> = PanelRegistry::all(cx)
            .into_iter()
            .filter(|d| layout.index_of(&d.id).map(|ix| !layout.panels[ix].visible).unwrap_or(true))
            .collect();
        // Group by module (sysmon, player, audio, ...) so related panels sit together.
        hidden.sort_by(|a, b| a.id.cmp(&b.id));
        let mut menu = div()
            .id("add-menu")
            .absolute()
            .top(px(toolbar_metrics(t.density).0 + 2.))
            .right(px(8.))
            .w(px(220.))
            // A short window (e.g. the top third of a portrait monitor) must
            // still reach every entry, so cap the height and scroll.
            .max_h(px(max_h.max(80.)))
            .overflow_y_scroll()
            .p(px(4.))
            .rounded(m.radius)
            .bg(t.surface_raised)
            .border_1()
            .border_color(t.border_strong)
            .shadow_lg()
            .occlude()
            .flex()
            .flex_col();
        if hidden.is_empty() {
            menu = menu.child(
                div().p(px(8.)).text_size(m.text_sm).text_color(t.text_faint).child("All panels are shown"),
            );
        }
        for d in hidden {
            let id = d.id.clone();
            let span = d.default_span;
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("add-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(m.radius_small)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.surface_hover))
                    .text_size(m.text_sm)
                    .text_color(t.text)
                    .child(d.icon.el().size(px(14.)).text_color(t.text_muted))
                    .child(d.title.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        Settings::update(cx, |c| c.layout.show(&id, span.0, span.1));
                        this.add_menu = false;
                        cx.notify();
                    })),
            );
        }
        menu
    }

    /// One card: header (icon, title, controls) over the panel's view.
    /// `ix` is the panel's index in the layout; `cell` its grid origin.
    fn card(
        &self,
        desc: &PanelDescriptor,
        view: AnyView,
        ix: usize,
        cell: (u8, u16),
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let t = cx.theme().clone();
        let m = t.metrics();
        let editing = self.editing && !focused;
        let title = desc.title.clone();
        let id = desc.id.clone();
        let group = SharedString::from(format!("card-{id}"));

        let toggle_focus = {
            let id = id.clone();
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.focused = if this.focused.as_ref() == Some(&id) { None } else { Some(id.clone()) };
                cx.notify();
            })
        };

        let mut header = div()
            .id(SharedString::from(format!("hdr-{id}")))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(18.))
            .child(desc.icon.el().size(px(12.)).text_color(t.text_faint))
            .child(
                div()
                    .text_size(m.text_xs)
                    .text_color(t.text_faint)
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(title.clone()),
            )
            .child(div().flex_1())
            .on_click({
                let id = id.clone();
                cx.listener(move |this, e: &ClickEvent, _, cx| {
                    if e.click_count() == 2 {
                        this.focused =
                            if this.focused.as_ref() == Some(&id) { None } else { Some(id.clone()) };
                        cx.notify();
                    }
                })
            });

        if editing {
            header = header
                .cursor_grab()
                .on_drag(DraggedPanel { ix, title: title.clone() }, |d, _: Point<Pixels>, _, cx| {
                    cx.new(|_| d.clone())
                })
                .child(
                    icon_button(SharedString::from(format!("x-{id}")), Icon::Close, px(11.), cx)
                        .tooltip(tooltip("Hide panel"))
                        .on_click(move |_, _, cx| Settings::update(cx, |c| c.layout.hide(ix))),
                );
        } else {
            header = header.child(
                div()
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .when(focused, |d| d.visible())
                    .child(
                        icon_button(SharedString::from(format!("f-{id}")), Icon::Focus, px(11.), cx)
                            .tooltip(tooltip(if focused { "Back to dashboard" } else { "Expand" }))
                            .on_click(toggle_focus),
                    ),
            );
        }

        let mut card = div()
            .id(group.clone())
            .group(group)
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(m.card_padding)
            .rounded(m.radius)
            .bg(t.surface)
            .border_1()
            .border_color(if editing { t.border_strong } else { t.border })
            .overflow_hidden()
            .child(header)
            .child(
                // Cached: a panel re-renders only when an entity it read
                // notifies (or on a full refresh), so a 30 Hz visualiser no
                // longer repaints every other card.
                div().flex_1().min_h_0().child(view.cached(gpui::StyleRefinement::default().size_full())),
            );

        if editing {
            let accent = t.accent;
            let raised = t.surface_raised;
            card = card
                .drag_over::<DraggedPanel>(move |s, _, _, _| s.border_color(accent).bg(raised))
                .on_drop(move |d: &DraggedPanel, _, cx| {
                    Settings::update(cx, |c| c.layout.move_panel(d.ix, ix))
                })
                .child(
                    div()
                        .id(SharedString::from(format!("rs-{id}")))
                        .absolute()
                        .right(px(1.))
                        .bottom(px(1.))
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(m.radius_small)
                        .cursor(CursorStyle::ResizeUpLeftDownRight)
                        .hover(|s| s.bg(t.surface_hover))
                        .tooltip(tooltip("Drag to resize"))
                        .child(Icon::ResizeCorner.el().size(px(11.)).text_color(t.text_faint))
                        .on_drag(
                            ResizeDrag { ix, col: cell.0, row: cell.1 },
                            |d, _: Point<Pixels>, _, cx| cx.new(|_| d.clone()),
                        ),
                );
        }
        card
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_size(m.text_sm)
            .text_color(t.text_faint)
            .child(Icon::Layout.el().size(px(28.)).text_color(t.text_faint))
            .child("No panels on the dashboard")
            .child(
                div()
                    .id("empty-edit")
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(m.radius_small)
                    .bg(t.surface_hover)
                    .text_color(t.text)
                    .cursor_pointer()
                    .child("Add panels")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editing = true;
                        this.add_menu = true;
                        cx.notify();
                    })),
            )
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let layout = Settings::get(cx).layout.clone();

        // Focus mode: one panel fills the window.
        let focused = self.focused.clone().and_then(|id| {
            let desc = PanelRegistry::get(cx, &id)?;
            let ix = layout.index_of(&id)?;
            Some((desc, ix))
        });
        if self.focused.is_some() && focused.is_none() {
            self.focused = None; // panel was hidden or unregistered
        }

        let content = if let Some((desc, ix)) = focused {
            let view = self.view_for(&desc.id, window, cx);
            match view {
                Some(view) => div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .px(m.gap)
                    .pb(m.gap)
                    .child(self.card(&desc, view, ix, (0, 0), true, cx).flex_1())
                    .into_any_element(),
                None => div().into_any_element(),
            }
        } else {
            let width = f32::from(window.viewport_size().width) - f32::from(m.gap) * 2.0;
            let columns = layout.columns.min(((width / MIN_COLUMN_WIDTH) as u8).max(1));
            let (placements, total_rows) = layout.place(columns, |id| PanelRegistry::get(cx, id).is_some());

            if placements.is_empty() {
                div().flex_1().child(self.empty_state(cx)).into_any_element()
            } else {
                let grid_height: Pixels =
                    m.row_height * total_rows as f32 + m.gap * (total_rows.saturating_sub(1)) as f32;
                let gap = f32::from(m.gap);
                let row_h = f32::from(m.row_height);
                let mut grid = div()
                    .id("grid")
                    .grid()
                    .grid_cols(columns as u16)
                    .grid_rows(total_rows.max(1))
                    .gap(m.gap)
                    .w_full()
                    .h(grid_height)
                    // Drag-to-resize: map the pointer to grid cells.
                    .on_drag_move::<ResizeDrag>(move |e: &DragMoveEvent<ResizeDrag>, _, cx| {
                        let d = e.drag(cx).clone();
                        let b = e.bounds;
                        let col_w = (f32::from(b.size.width) - gap * (columns as f32 - 1.0)) / columns as f32;
                        let left = f32::from(b.origin.x) + d.col as f32 * (col_w + gap);
                        let top = f32::from(b.origin.y) + d.row as f32 * (row_h + gap);
                        let pos = e.event.position;
                        let cols = span_for(f32::from(pos.x) - left, col_w, gap, columns - d.col);
                        let rows = span_for(f32::from(pos.y) - top, row_h, gap, MAX_ROW_SPAN);
                        let slot =
                            Settings::get(cx).layout.panels.get(d.ix).map(|p| (p.col_span, p.row_span));
                        if slot.is_some() && slot != Some((cols, rows)) {
                            Settings::update(cx, |c| {
                                let p = &mut c.layout.panels[d.ix];
                                p.col_span = cols;
                                p.row_span = rows;
                            });
                        }
                    });

                for p in placements {
                    let slot = &layout.panels[p.ix];
                    let Some(desc) = PanelRegistry::get(cx, &slot.id) else { continue };
                    let Some(view) = self.view_for(&slot.id, window, cx) else { continue };
                    let card = self
                        .card(&desc, view, p.ix, (p.col, p.row), false, cx)
                        .col_start(p.col as i16 + 1)
                        .col_span(p.cols as u16)
                        .row_start(p.row as i16 + 1)
                        .row_span(p.rows as u16);
                    grid = grid.child(card);
                }

                div()
                    .id("dashboard-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px(m.gap)
                    .pb(m.gap)
                    .child(grid)
                    .into_any_element()
            }
        };

        let hint = self.editing && self.focused.is_none();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.window_background())
            .font_family(t.font_family.clone())
            .text_color(t.text)
            .text_size(m.text_md)
            .child(self.toolbar(f32::from(window.viewport_size().width), cx))
            .when(hint, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(m.gap)
                        .pb(px(4.))
                        .text_size(m.text_xs)
                        .text_color(t.text_faint)
                        .child("Drag a header onto another card to move it · drag the corner to resize · × hides"),
                )
            })
            .child(content)
            .when(self.add_menu, |d| {
                let max_h = f32::from(window.viewport_size().height) - toolbar_metrics(cx.theme().density).0 - 12.;
                d.child(self.add_menu(max_h, cx))
            })
            .when(self.settings_open, |d| {
                let close = cx.listener(|this, _: &(), _, cx| {
                    this.settings_open = false;
                    cx.notify();
                });
                d.child(settings_sheet(move |window, cx| close(&(), window, cx), cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::span_for;

    #[test]
    fn resize_snaps_halfway() {
        // 100px cells, 10px gap.
        assert_eq!(span_for(5.0, 100.0, 10.0, 6), 1);
        assert_eq!(span_for(100.0, 100.0, 10.0, 6), 1); // right edge of one cell
        assert_eq!(span_for(150.0, 100.0, 10.0, 6), 1); // 40% into the next
        assert_eq!(span_for(170.0, 100.0, 10.0, 6), 2); // past halfway
        assert_eq!(span_for(500.0, 100.0, 10.0, 3), 3); // clamped
        assert_eq!(span_for(-40.0, 100.0, 10.0, 3), 1);
    }
}
