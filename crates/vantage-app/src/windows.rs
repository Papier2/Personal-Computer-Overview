//! Window management: the dashboard window and the mini-player window.
//!
//! They are separate windows because they want different decorations: the
//! dashboard uses KDE's normal (server-side) title bar; the mini-player is a
//! borderless card you drag by its body.

use gpui::{
    App, AppContext as _, Bounds, Size, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, px, size,
};
use vantage_core::config::ViewMode;
use vantage_ui::{ActiveTheme, Settings};

use crate::dashboard::Dashboard;
use crate::mini::MiniWindow;

fn background(cx: &App) -> WindowBackgroundAppearance {
    if cx.theme().opacity < 1.0 {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

pub fn open_dashboard(cx: &mut App) {
    let w = Settings::get(cx).window.clone();
    let bounds = Bounds::centered(None, size(px(w.width), px(w.height)), cx);
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("Vantage".into()), ..Default::default() }),
        app_id: Some("vantage".into()),
        window_min_size: Some(Size { width: px(260.), height: px(200.) }),
        window_background: background(cx),
        ..Default::default()
    };
    if let Err(e) = cx.open_window(opts, |window, cx| cx.new(|cx| Dashboard::new(window, cx))) {
        log::error!("failed to open dashboard window: {e:#}");
        cx.quit();
    }
}

pub fn open_mini(cx: &mut App) {
    let w = Settings::get(cx).window.clone();
    let bounds = Bounds::centered(None, size(px(w.mini_width), px(w.mini_height)), cx);
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("Vantage mini".into()), ..Default::default() }),
        app_id: Some("vantage-mini".into()),
        window_decorations: Some(WindowDecorations::Client),
        window_min_size: Some(Size { width: px(240.), height: px(72.) }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    if let Err(e) = cx.open_window(opts, |window, cx| cx.new(|cx| MiniWindow::new(window, cx))) {
        log::error!("failed to open mini window: {e:#}");
        cx.quit();
    }
}

/// Switches between dashboard and mini-player. Opens the new window first so
/// the app never has zero windows (which would quit it).
pub fn switch_to(mode: ViewMode, window: &mut gpui::Window, cx: &mut App) {
    Settings::update(cx, |c| c.window.mode = mode);
    match mode {
        ViewMode::Dashboard => open_dashboard(cx),
        ViewMode::Mini => open_mini(cx),
    }
    window.remove_window();
}
