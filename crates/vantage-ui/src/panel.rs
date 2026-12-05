//! Panel registry: how modules put things on the dashboard.
//!
//! A *panel* is any GPUI view (`Entity<V: Render>`) that fills one dashboard
//! card. The dashboard (in `vantage-app`) draws the card chrome — title, drag
//! handle, resize/hide controls — and your view draws only the content, so all
//! panels look consistent. Content must adapt to whatever size it's given:
//! use `size_full()` and drop secondary details when small (see
//! `widgets::is_compact`).
//!
//! Each workstream crate exposes one `pub fn init(cx: &mut App)` that starts
//! its background services and registers its panels:
//!
//! ```ignore
//! pub fn init(cx: &mut App) {
//!     let store = cx.new(|cx| SysmonStore::new(cx));
//!     PanelRegistry::register(cx, PanelDescriptor::new(
//!         "sysmon.cpu", "CPU", Icon::Cpu, (2, 2),
//!         move |_window, cx| cx.new(|cx| CpuPanel::new(store.clone(), cx)).into(),
//!     ));
//! }
//! ```

use std::rc::Rc;

use gpui::{AnyView, App, Global, SharedString, Window};

use crate::icons::Icon;

pub type BuildPanel = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

#[derive(Clone)]
pub struct PanelDescriptor {
    /// Namespaced id, e.g. `"sysmon.cpu"`. Stored in the user's layout config,
    /// so never rename one without a migration.
    pub id: SharedString,
    pub title: SharedString,
    pub icon: Icon,
    /// (columns, rows) used when the user first adds the panel.
    pub default_span: (u8, u8),
    pub build: BuildPanel,
}

impl PanelDescriptor {
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: Icon,
        default_span: (u8, u8),
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        Self { id: id.into(), title: title.into(), icon, default_span, build: Rc::new(build) }
    }
}

#[derive(Default)]
pub struct PanelRegistry {
    panels: Vec<PanelDescriptor>,
    mini: Option<BuildPanel>,
}

impl Global for PanelRegistry {}

impl PanelRegistry {
    fn get_mut(cx: &mut App) -> &mut Self {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        cx.global_mut::<Self>()
    }

    /// Registers a dashboard panel. Re-registering an id replaces it.
    pub fn register(cx: &mut App, panel: PanelDescriptor) {
        let reg = Self::get_mut(cx);
        reg.panels.retain(|p| p.id != panel.id);
        reg.panels.push(panel);
    }

    /// Registers the view shown in mini-player mode (owned by `vantage-player`).
    pub fn register_mini(cx: &mut App, build: impl Fn(&mut Window, &mut App) -> AnyView + 'static) {
        Self::get_mut(cx).mini = Some(Rc::new(build));
    }

    pub fn get(cx: &App, id: &str) -> Option<PanelDescriptor> {
        cx.try_global::<Self>()?.panels.iter().find(|p| p.id.as_ref() == id).cloned()
    }

    pub fn all(cx: &App) -> Vec<PanelDescriptor> {
        cx.try_global::<Self>().map(|r| r.panels.clone()).unwrap_or_default()
    }

    pub fn mini(cx: &App) -> Option<BuildPanel> {
        cx.try_global::<Self>().and_then(|r| r.mini.clone())
    }
}
