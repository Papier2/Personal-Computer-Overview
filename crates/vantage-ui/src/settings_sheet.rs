//! The appearance & layout settings sheet: a narrow panel that slides over
//! the right edge of the dashboard. Stateless: it reads `Settings`/`UiPrefs`
//! on every render and writes straight back, so changes apply live.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, FontWeight, Hsla, IntoElement, ParentElement,
    SharedString, Styled, Window, div, ease_out_quint, prelude::*, px, rgb,
};
use vantage_core::bus::Rgb;
use vantage_core::config::ThemeMode;
use vantage_core::layout::{Density, MAX_COLUMNS};

use crate::icons::Icon;
use crate::palette::{ACCENTS, PALETTES};
use crate::prefs::{GraphStyle, UiPrefs};
use crate::presets::PRESETS;
use crate::settings::Settings;
use crate::theme::{ActiveTheme, apply};
use crate::widgets::{icon_button, section, segmented, setting_row, swatch, toggle};

pub const SHEET_WIDTH: f32 = 300.0;

fn update(cx: &mut App, f: impl FnOnce(&mut vantage_core::AppConfig)) {
    Settings::update(cx, f);
    apply(cx);
}

/// Renders the sheet. `on_close` is called by the close button.
pub fn settings_sheet(on_close: impl Fn(&mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let t = cx.theme().clone();
    let m = t.metrics();
    let cfg = Settings::get(cx).clone();
    let prefs = UiPrefs::get(cx);
    let on_close = Rc::new(on_close);

    // --- Theme ---------------------------------------------------------
    let mode_ix = if cfg.appearance.theme == ThemeMode::Dark { 0 } else { 1 };
    let mode = segmented(
        "set-mode",
        &["Dark", "Light"],
        mode_ix,
        |i, _, cx| {
            update(cx, |c| c.appearance.theme = if i == 0 { ThemeMode::Dark } else { ThemeMode::Light })
        },
        cx,
    );

    let mut palettes = div().grid().grid_cols(2).gap(px(6.));
    for p in PALETTES {
        let sw = p.swatch(cfg.appearance.theme);
        let selected = p.id == t.palette;
        let id = p.id;
        let accent = t.accent;
        palettes = palettes.child(
            div()
                .id(SharedString::from(format!("pal-{id}")))
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(6.))
                .rounded(m.radius_small)
                .bg(rgb(sw.background))
                .border_1()
                .border_color(if selected { t.accent } else { t.border })
                .cursor_pointer()
                .hover(|s| s.border_color(t.border_strong))
                .on_click(move |_, _, cx| UiPrefs::update(cx, |p| p.palette = id.into()))
                .child(
                    div()
                        .flex()
                        .gap(px(3.))
                        .child(div().h(px(14.)).flex_1().rounded(px(3.)).bg(rgb(sw.surface)))
                        .child(div().h(px(14.)).w(px(10.)).rounded(px(3.)).bg(accent)),
                )
                .child(div().text_size(m.text_xs).text_color(rgb(sw.text_muted)).child(p.name)),
        );
    }

    let mut accents = div().flex().flex_wrap().gap(px(4.));
    let configured = Rgb::parse_hex(&cfg.appearance.accent);
    for (name, hex) in ACCENTS {
        let rgbv = Rgb::parse_hex(hex).unwrap_or(Rgb(0x7c, 0x6c, 0xff));
        let color: Hsla = t.accent_for(Some(rgbv));
        // Show the contrast-adjusted colour so what you pick is what you get.
        let hex = hex.to_string();
        accents = accents.child(
            swatch(SharedString::from(format!("acc-{name}")), color, configured == Some(rgbv), cx)
                .tooltip(crate::widgets::tooltip(*name))
                .on_click(move |_, _, cx| {
                    let hex = hex.clone();
                    update(cx, move |c| c.appearance.accent = hex)
                }),
        );
    }

    let dynamic = cfg.appearance.dynamic_accent;
    let reactive = cfg.appearance.audio_reactive;

    let opacity_steps = [1.0f32, 0.95, 0.9, 0.8, 0.7];
    let opacity_ix = opacity_steps
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - cfg.appearance.opacity).abs().total_cmp(&(b.1 - cfg.appearance.opacity).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let opacity = segmented(
        "set-opacity",
        &["100", "95", "90", "80", "70"],
        opacity_ix,
        move |i, _, cx| update(cx, |c| c.appearance.opacity = opacity_steps[i]),
        cx,
    );

    // --- Graphs --------------------------------------------------------
    let graph_ix = GraphStyle::ALL.iter().position(|s| *s == prefs.graph_style).unwrap_or(0);
    let labels: Vec<&str> = GraphStyle::ALL.iter().map(|s| s.label()).collect();
    let graphs = segmented(
        "set-graph",
        &labels,
        graph_ix,
        |i, _, cx| UiPrefs::update(cx, |p| p.graph_style = GraphStyle::ALL[i]),
        cx,
    );

    // --- Layout --------------------------------------------------------
    let density_ix = if prefs.auto_density {
        0
    } else if cfg.layout.density == Density::Compact {
        1
    } else {
        2
    };
    let density = segmented(
        "set-density",
        &["Auto", "Compact", "Roomy"],
        density_ix,
        |i, _, cx| {
            UiPrefs::update(cx, |p| p.auto_density = i == 0);
            if i > 0 {
                let d = if i == 1 { Density::Compact } else { Density::Comfortable };
                update(cx, |c| c.layout.density = d);
            }
        },
        cx,
    );

    let col_labels: Vec<String> = (1..=MAX_COLUMNS).map(|n| n.to_string()).collect();
    let col_refs: Vec<&str> = col_labels.iter().map(|s| s.as_str()).collect();
    let columns = segmented(
        "set-cols",
        &col_refs,
        (cfg.layout.columns.max(1) - 1) as usize,
        |i, _, cx| update(cx, |c| c.layout.columns = i as u8 + 1),
        cx,
    );

    let mut presets = div().flex().flex_col().gap(px(2.));
    for p in PRESETS {
        let built = (p.build)();
        let current = built.panels == cfg.layout.panels && built.columns == cfg.layout.columns;
        presets = presets.child(
            div()
                .id(SharedString::from(format!("preset-{}", p.id)))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(5.))
                .rounded(m.radius_small)
                .cursor_pointer()
                .when(current, |d| d.bg(t.accent_wash()))
                .hover(|s| s.bg(t.surface_hover))
                .on_click(move |_, _, cx| {
                    let layout = built.clone();
                    update(cx, move |c| c.layout = layout)
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(m.text_sm).text_color(t.text).child(p.name))
                        .child(
                            div()
                                .text_size(m.text_xs)
                                .text_color(t.text_faint)
                                .truncate()
                                .child(p.description),
                        ),
                )
                .when(current, |d| d.child(Icon::Check.el().size(px(12.)).text_color(t.accent))),
        );
    }

    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(32.))
        .px(px(12.))
        .border_b_1()
        .border_color(t.border)
        .child(
            div()
                .flex_1()
                .text_size(m.text_sm)
                .font_weight(FontWeight::SEMIBOLD)
                .child("Appearance & layout"),
        )
        .child(icon_button("set-close", Icon::Close, px(12.), cx).on_click({
            let on_close = on_close.clone();
            move |_, window, cx| on_close(window, cx)
        }));

    let animations = prefs.animations;
    let mini_vis = prefs.mini_visualizer;
    let on_top = cfg.window.mini_always_on_top;

    let body = div()
        .id("settings-body")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(12.))
        .pb(px(12.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(section("THEME", cx))
        .child(mode)
        .child(palettes)
        .child(section("ACCENT", cx))
        .child(accents)
        .child(setting_row(
            "Follow album art",
            Some("Accent takes the cover's colour"),
            toggle("set-dynamic", dynamic, cx)
                .on_click(move |_, _, cx| update(cx, |c| c.appearance.dynamic_accent = !dynamic)),
            cx,
        ))
        .child(setting_row(
            "React to audio",
            Some("Accents pulse gently with the beat"),
            toggle("set-reactive", reactive, cx)
                .on_click(move |_, _, cx| update(cx, |c| c.appearance.audio_reactive = !reactive)),
            cx,
        ))
        .child(section("WINDOW OPACITY %", cx))
        .child(opacity)
        .when(cfg.appearance.opacity >= 1.0, |d| {
            d.child(
                div()
                    .text_size(m.text_xs)
                    .text_color(t.text_faint)
                    .child("Turning transparency on takes effect after reopening the window."),
            )
        })
        .child(section("GRAPHS", cx))
        .child(graphs)
        .child(section("LAYOUT", cx))
        .child(setting_row("Density", None, density, cx))
        .child(setting_row("Columns", None, columns, cx))
        .child(presets)
        .child(section("MOTION & MINI-PLAYER", cx))
        .child(setting_row(
            "Animations",
            Some("Short slides and colour fades"),
            toggle("set-anim", animations, cx)
                .on_click(move |_, _, cx| UiPrefs::update(cx, |p| p.animations = !animations)),
            cx,
        ))
        .child(setting_row(
            "Mini visualiser",
            Some("Faint spectrum behind the mini-player"),
            toggle("set-minivis", mini_vis, cx)
                .on_click(move |_, _, cx| UiPrefs::update(cx, |p| p.mini_visualizer = !mini_vis)),
            cx,
        ))
        .child(setting_row(
            "Mini-player on top",
            Some("Best effort on Wayland"),
            toggle("set-ontop", on_top, cx)
                .on_click(move |_, _, cx| update(cx, |c| c.window.mini_always_on_top = !on_top)),
            cx,
        ));

    let sheet = div()
        .id("settings-sheet")
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(px(SHEET_WIDTH))
        .flex()
        .flex_col()
        .bg(t.surface)
        .border_l_1()
        .border_color(t.border_strong)
        .shadow_lg()
        .occlude()
        .child(header)
        .child(body);

    if t.animations {
        sheet
            .with_animation(
                "settings-slide",
                Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                |s, d| s.right(px(-SHEET_WIDTH * (1.0 - d))).opacity(0.4 + 0.6 * d),
            )
            .into_any_element()
    } else {
        sheet.into_any_element()
    }
}
