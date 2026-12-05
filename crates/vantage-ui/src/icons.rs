//! Built-in icon set (24×24, 2px stroke, hand-drawn in the Lucide style) and
//! the app's GPUI `AssetSource`. GPUI renders SVGs as an alpha mask, so set the
//! colour with `.text_color(..)` on the `svg()` element.
//!
//! To add an icon: add a variant, its file name, and its SVG body below.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, IntoElement, SharedString, Styled, Svg, svg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Volume,
    VolumeMute,
    Close,
    Plus,
    Grip,
    Minimize,
    Maximize,
    Settings,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Music,
    Wave,
    Layout,
    ArrowsH,
    ArrowsV,
    Sun,
    Moon,
    Check,
    Focus,
    ResizeCorner,
}

impl Icon {
    pub fn name(self) -> &'static str {
        match self {
            Icon::Play => "play",
            Icon::Pause => "pause",
            Icon::Next => "next",
            Icon::Previous => "previous",
            Icon::Shuffle => "shuffle",
            Icon::Repeat => "repeat",
            Icon::Volume => "volume",
            Icon::VolumeMute => "volume-mute",
            Icon::Close => "close",
            Icon::Plus => "plus",
            Icon::Grip => "grip",
            Icon::Minimize => "minimize",
            Icon::Maximize => "maximize",
            Icon::Settings => "settings",
            Icon::Cpu => "cpu",
            Icon::Memory => "memory",
            Icon::Gpu => "gpu",
            Icon::Disk => "disk",
            Icon::Network => "network",
            Icon::Music => "music",
            Icon::Wave => "wave",
            Icon::Layout => "layout",
            Icon::ArrowsH => "arrows-h",
            Icon::ArrowsV => "arrows-v",
            Icon::Sun => "sun",
            Icon::Moon => "moon",
            Icon::Check => "check",
            Icon::Focus => "focus",
            Icon::ResizeCorner => "resize-corner",
        }
    }

    pub fn path(self) -> SharedString {
        format!("icons/{}.svg", self.name()).into()
    }

    /// An `svg()` element for this icon; style it with `.size_*()` and `.text_color()`.
    pub fn el(self) -> Svg {
        svg().path(self.path()).flex_none()
    }

    fn body(self) -> &'static str {
        match self {
            Icon::Play => r#"<path d="M7 4.5v15l12-7.5z" fill="black"/>"#,
            Icon::Pause => {
                r#"<rect x="6" y="4.5" width="4" height="15" rx="1" fill="black"/><rect x="14" y="4.5" width="4" height="15" rx="1" fill="black"/>"#
            }
            Icon::Next => {
                r#"<path d="M5 5v14l10-7z" fill="black"/><rect x="16.5" y="5" width="2.5" height="14" rx="1" fill="black"/>"#
            }
            Icon::Previous => {
                r#"<path d="M19 5v14L9 12z" fill="black"/><rect x="5" y="5" width="2.5" height="14" rx="1" fill="black"/>"#
            }
            Icon::Shuffle => {
                r#"<path d="M3 7h3c4 0 6 10 10 10h4M17 14l3 3-3 3M3 17h3c1.6 0 2.8-1.4 3.8-3M14 7h6M17 4l3 3-3 3" stroke="black" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::Repeat => {
                r#"<path d="M4 11V9a3 3 0 0 1 3-3h13M17 3l3 3-3 3M20 13v2a3 3 0 0 1-3 3H4M7 21l-3-3 3-3" stroke="black" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::Volume => {
                r#"<path d="M4 9h4l5-4v14l-5-4H4z" fill="black"/><path d="M16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11" stroke="black" stroke-width="2" fill="none" stroke-linecap="round"/>"#
            }
            Icon::VolumeMute => {
                r#"<path d="M4 9h4l5-4v14l-5-4H4z" fill="black"/><path d="M16 9l5 6M21 9l-5 6" stroke="black" stroke-width="2" fill="none" stroke-linecap="round"/>"#
            }
            Icon::Close => {
                r#"<path d="M6 6l12 12M18 6L6 18" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Plus => {
                r#"<path d="M12 5v14M5 12h14" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Grip => {
                r#"<g fill="black"><circle cx="9" cy="6" r="1.6"/><circle cx="15" cy="6" r="1.6"/><circle cx="9" cy="12" r="1.6"/><circle cx="15" cy="12" r="1.6"/><circle cx="9" cy="18" r="1.6"/><circle cx="15" cy="18" r="1.6"/></g>"#
            }
            Icon::Minimize => {
                r#"<path d="M4 14h6v6M20 10h-6V4M14 10l7-7M3 21l7-7" stroke="black" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::Maximize => {
                r#"<path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" stroke="black" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::Settings => {
                r#"<circle cx="12" cy="12" r="3" stroke="black" stroke-width="2" fill="none"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Cpu => {
                r#"<rect x="5" y="5" width="14" height="14" rx="2" stroke="black" stroke-width="2" fill="none"/><rect x="9" y="9" width="6" height="6" fill="black"/><path d="M9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Memory => {
                r#"<rect x="2" y="7" width="20" height="10" rx="2" stroke="black" stroke-width="2" fill="none"/><path d="M6 11v2M10 11v2M14 11v2M18 11v2M6 17v3M18 17v3" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Gpu => {
                r#"<rect x="2" y="6" width="20" height="12" rx="2" stroke="black" stroke-width="2" fill="none"/><circle cx="9" cy="12" r="3" stroke="black" stroke-width="2" fill="none"/><path d="M15 10h3M15 14h3" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Disk => {
                r#"<ellipse cx="12" cy="6" rx="8" ry="3" stroke="black" stroke-width="2" fill="none"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3" stroke="black" stroke-width="2" fill="none"/>"#
            }
            Icon::Network => {
                r#"<path d="M7 4v16M7 20l-3-3M7 20l3-3M17 20V4M17 4l-3 3M17 4l3 3" stroke="black" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::Music => {
                r#"<path d="M9 18V5l11-2v13" stroke="black" stroke-width="2" fill="none" stroke-linejoin="round"/><circle cx="6" cy="18" r="3" fill="black"/><circle cx="17" cy="16" r="3" fill="black"/>"#
            }
            Icon::Wave => {
                r#"<path d="M3 12h2M7 8v8M11 4v16M15 7v10M19 10v4M21 12h0" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Layout => {
                r#"<rect x="3" y="3" width="18" height="18" rx="2" stroke="black" stroke-width="2" fill="none"/><path d="M3 10h18M10 10v11" stroke="black" stroke-width="2"/>"#
            }
            Icon::ArrowsH => {
                r#"<path d="M3 12h18M7 8l-4 4 4 4M17 8l4 4-4 4" stroke="black" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::ArrowsV => {
                r#"<path d="M12 3v18M8 7l4-4 4 4M8 17l4 4 4-4" stroke="black" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::Sun => {
                r#"<circle cx="12" cy="12" r="4" fill="black"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
            Icon::Moon => r#"<path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z" fill="black"/>"#,
            Icon::Check => {
                r#"<path d="M5 12.5l4.5 4.5L19 7.5" stroke="black" stroke-width="2.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
            }
            Icon::Focus => {
                r#"<path d="M4 9V5a1 1 0 0 1 1-1h4M15 4h4a1 1 0 0 1 1 1v4M20 15v4a1 1 0 0 1-1 1h-4M9 20H5a1 1 0 0 1-1-1v-4" stroke="black" stroke-width="2" fill="none" stroke-linecap="round"/>"#
            }
            Icon::ResizeCorner => {
                r#"<path d="M20 10L10 20M20 15l-5 5M20 5L5 20" stroke="black" stroke-width="2" stroke-linecap="round"/>"#
            }
        }
    }

    const ALL: [Icon; 29] = [
        Icon::Play,
        Icon::Pause,
        Icon::Next,
        Icon::Previous,
        Icon::Shuffle,
        Icon::Repeat,
        Icon::Volume,
        Icon::VolumeMute,
        Icon::Close,
        Icon::Plus,
        Icon::Grip,
        Icon::Minimize,
        Icon::Maximize,
        Icon::Settings,
        Icon::Cpu,
        Icon::Memory,
        Icon::Gpu,
        Icon::Disk,
        Icon::Network,
        Icon::Music,
        Icon::Wave,
        Icon::Layout,
        Icon::ArrowsH,
        Icon::ArrowsV,
        Icon::Sun,
        Icon::Moon,
        Icon::Check,
        Icon::Focus,
        Icon::ResizeCorner,
    ];
}

impl IntoElement for Icon {
    type Element = Svg;
    fn into_element(self) -> Self::Element {
        self.el()
    }
}

/// Serves `icons/*.svg` from the built-in set. Modules that need other assets
/// (e.g. album art) load them from disk via `gpui::img(path)` instead.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let Some(name) = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg")) else {
            return Ok(None);
        };
        Ok(Icon::ALL.iter().find(|i| i.name() == name).map(|i| {
            Cow::Owned(
                format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{}</svg>"#,
                    i.body()
                )
                .into_bytes(),
            )
        }))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Icon::ALL.iter().map(|i| i.path()).filter(|p| p.starts_with(path)).collect())
    }
}
