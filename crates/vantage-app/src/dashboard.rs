//! The main dashboard: a slim toolbar over a dense, reflowing grid of panel
//! cards. Layout lives in `Settings` (persisted); this view only renders it
//! and turns user gestures (drag, resize, hide, add) into layout edits.

use std::collections::HashMap;

use gpui::{
    AnyView, App, Context, FontWeight, IntoElement, ParentElement, Pixels, Point, Render, SharedString,
    Styled, Window, div, prelude::*, px,
};
use vantage_core::config::{ThemeMode, ViewMode};
use vantage_core::layout::{Density, Layout, Preset};
use vantage_ui::widgets::icon_button;
use vantage_ui::{ActiveTheme, Icon, PanelRegistry, Settings};

/// Minimum comfortable card width; narrower windows reflow to fewer columns.
const MIN_COLUMN_WIDTH: f32 = 230.0;

pub struct Dashboard {
    views: HashMap<SharedString, AnyView>,
    editing: bool,
    add_menu: bool,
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

impl Dashboard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_bounds(window, |_, window, cx| {
            let b = window.bounds().size;
            Settings::update_unsaved(cx, |c| {
                c.window.width = f32::from(b.width);
                c.window.height = f32::from(b.height);
            });
        })
        .detach();
        Self { views: HashMap::new(), editing: false, add_menu: false }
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

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let editing = self.editing;
        let density = Settings::get(cx).layout.density;
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(30.))
            .px(m.gap)
            .gap(px(2.))
            .child(div().size(px(8.)).rounded_full().bg(t.accent).mr(px(6.)))
            .child(
                div()
                    .text_size(m.text_sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_muted)
                    .child("Vantage"),
            )
            .child(div().flex_1())
            .when(editing, |d| {
                d.child(icon_button("tb-add", Icon::Plus, px(14.), cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.add_menu = !this.add_menu;
                        cx.notify();
                    },
                )))
                .child(icon_button("tb-preset", Icon::Layout, px(14.), cx).on_click(
                    cx.listener(|_, _, _, cx| {
                        // Cycle presets: dashboard ↔ compact.
                        let next = if Settings::get(cx).layout.columns > 2 {
                            Preset::Compact
                        } else {
                            Preset::Dashboard
                        };
                        Settings::update(cx, |c| c.layout = Layout::preset(next));
                        crate::apply_theme(cx);
                    }),
                ))
            })
            .child(icon_button("tb-density", Icon::ArrowsV, px(14.), cx).on_click(cx.listener(
                move |_, _, _, cx| {
                    Settings::update(cx, |c| {
                        c.layout.density = match density {
                            Density::Compact => Density::Comfortable,
                            Density::Comfortable => Density::Compact,
                        }
                    });
                    crate::apply_theme(cx);
                },
            )))
            .child(icon_button("tb-theme", Icon::Settings, px(14.), cx).on_click(cx.listener(
                |_, _, _, cx| {
                    Settings::update(cx, |c| {
                        c.appearance.theme = match c.appearance.theme {
                            ThemeMode::Dark => ThemeMode::Light,
                            ThemeMode::Light => ThemeMode::Dark,
                        }
                    });
                    crate::apply_theme(cx);
                },
            )))
            .child({
                let b = icon_button("tb-edit", Icon::Grip, px(14.), cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.editing = !this.editing;
                        this.add_menu = false;
                        cx.notify();
                    },
                ));
                if editing { b.bg(t.accent.opacity(0.2)) } else { b }
            })
            .child(
                icon_button("tb-mini", Icon::Minimize, px(14.), cx)
                    .on_click(|_, window, cx| crate::windows::switch_to(ViewMode::Mini, window, cx)),
            )
    }

    fn add_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let layout = Settings::get(cx).layout.clone();
        let hidden: Vec<_> = PanelRegistry::all(cx)
            .into_iter()
            .filter(|d| layout.index_of(&d.id).map(|ix| !layout.panels[ix].visible).unwrap_or(true))
            .collect();
        let mut menu = div()
            .absolute()
            .top(px(32.))
            .right(px(8.))
            .w(px(220.))
            .p(px(4.))
            .rounded(m.radius)
            .bg(t.surface_raised)
            .border_1()
            .border_color(t.border_strong)
            .shadow_lg()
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
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let layout = Settings::get(cx).layout.clone();

        let width = f32::from(window.viewport_size().width) - f32::from(m.gap) * 2.0;
        let columns = layout.columns.min(((width / MIN_COLUMN_WIDTH) as u8).max(1));
        let (placements, total_rows) = layout.place(columns, |id| PanelRegistry::get(cx, id).is_some());
        let grid_height: Pixels =
            m.row_height * total_rows as f32 + m.gap * (total_rows.saturating_sub(1)) as f32;

        let mut grid = div()
            .grid()
            .grid_cols(columns as u16)
            .grid_rows(total_rows.max(1))
            .gap(m.gap)
            .w_full()
            .h(grid_height);

        for p in placements {
            let slot = &layout.panels[p.ix];
            let Some(desc) = PanelRegistry::get(cx, &slot.id) else { continue };
            let Some(view) = self.view_for(&slot.id, window, cx) else { continue };
            let ix = p.ix;
            let editing = self.editing;
            let title = desc.title.clone();

            let mut header = div()
                .id(SharedString::from(format!("hdr-{}", slot.id)))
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
                        .child(title.clone()),
                )
                .child(div().flex_1());
            if editing {
                header = header
                    .cursor_grab()
                    .on_drag(DraggedPanel { ix, title: title.clone() }, |d, _: Point<Pixels>, _, cx| {
                        cx.new(|_| d.clone())
                    })
                    .child(
                        icon_button(SharedString::from(format!("w-{ix}")), Icon::ArrowsH, px(11.), cx)
                            .on_click(move |_, _, cx| Settings::update(cx, |c| c.layout.cycle_width(ix))),
                    )
                    .child(
                        icon_button(SharedString::from(format!("h-{ix}")), Icon::ArrowsV, px(11.), cx)
                            .on_click(move |_, _, cx| Settings::update(cx, |c| c.layout.cycle_height(ix))),
                    )
                    .child(
                        icon_button(SharedString::from(format!("x-{ix}")), Icon::Close, px(11.), cx)
                            .on_click(move |_, _, cx| Settings::update(cx, |c| c.layout.hide(ix))),
                    );
            }

            let card = div()
                .id(SharedString::from(format!("card-{}", slot.id)))
                .col_start(p.col as i16 + 1)
                .col_span(p.cols as u16)
                .row_start(p.row as i16 + 1)
                .row_span(p.rows as u16)
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(m.card_padding)
                .rounded(m.radius)
                .bg(t.surface)
                .border_1()
                .border_color(if editing { t.border_strong } else { t.border })
                .overflow_hidden()
                .drag_over::<DraggedPanel>(move |s, _, _, _| s.border_color(t.accent).bg(t.surface_raised))
                .on_drop(move |d: &DraggedPanel, _, cx| {
                    Settings::update(cx, |c| c.layout.move_panel(d.ix, ix))
                })
                .child(header)
                .child(div().flex_1().min_h_0().child(view));
            grid = grid.child(card);
        }

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.window_background())
            .font_family(t.font_family.clone())
            .text_color(t.text)
            .text_size(m.text_md)
            .child(self.toolbar(cx))
            .child(div().id("dashboard-scroll").flex_1().overflow_y_scroll().px(m.gap).pb(m.gap).child(grid))
            .when(self.add_menu, |d| d.child(self.add_menu(cx)))
    }
}
