//! Vantage: a desktop command centre (system monitor + audio visualiser +
//! music player) for KDE Plasma. See docs/ARCHITECTURE.md.

mod dashboard;
mod mini;
mod windows;

use gpui::{App, Application};
use vantage_core::AppConfig;
use vantage_core::config::ViewMode;
use vantage_ui::bus::Bus;
use vantage_ui::{Assets, Settings, Theme};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    Application::new().with_assets(Assets).run(|cx: &mut App| {
        let path = std::env::var_os("VANTAGE_CONFIG").map(Into::into).unwrap_or_else(AppConfig::default_path);
        Settings::init(cx, path);
        apply_theme(cx);
        Bus::init(cx);

        // Each workstream's single entry point. Order doesn't matter.
        vantage_sysmon::init(cx);
        vantage_player::init(cx);
        vantage_audio::init(cx);
        vantage_desktop::init(cx);

        match Settings::get(cx).window.mode {
            ViewMode::Dashboard => windows::open_dashboard(cx),
            ViewMode::Mini => windows::open_mini(cx),
        }

        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                Settings::save(cx);
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// (Re)builds the theme from settings, keeping any album-art accent.
pub fn apply_theme(cx: &mut App) {
    let cfg = Settings::get(cx);
    let mut theme = Theme::from_appearance(&cfg.appearance, cfg.layout.density);
    if let Some(old) = cx.try_global::<Theme>() {
        if old.accent != old.accent_configured {
            theme.accent = old.accent;
            theme.chart[0] = old.accent;
        }
        theme.pulse = old.pulse;
    }
    cx.set_global(theme);
    cx.refresh_windows();
}
