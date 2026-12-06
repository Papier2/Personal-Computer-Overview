//! Library and queue dashboard panels (`player.library`, `player.queue`).

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable, FontWeight, ImageSource, IntoElement,
    ObjectFit, ParentElement, PathPromptOptions, Render, SharedString, Styled, StyledImage as _,
    Subscription, UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};
use vantage_core::bus::PlayerCommand;
use vantage_core::format;
use vantage_ui::widgets::{mono, unavailable};
use vantage_ui::{ActiveTheme, Icon};

use crate::engine::{EngineMsg, EngineStatus};
use crate::library::{FolderNode, Group, Library, Track, folder_playlists, plural};
use crate::store::{PlayerStore, ScanState, repeat_label};
use crate::ui::{FieldEvent, TextField, text_button, tool_button};

const TRACK_ROW_H: f32 = 34.;
const GROUP_ROW_H: f32 = 46.;

fn minutes(d: Duration) -> String {
    let m = (d.as_secs() + 30) / 60;
    if m >= 60 { format!("{} h {} min", m / 60, m % 60) } else { format!("{m} min") }
}

fn art_thumb(path: Option<&PathBuf>, size: f32, cx: &App) -> gpui::Div {
    let t = cx.theme();
    let d = div()
        .size(px(size))
        .flex_none()
        .rounded(t.metrics().radius_small)
        .overflow_hidden()
        .bg(t.surface_hover)
        .flex()
        .items_center()
        .justify_center();
    match path {
        Some(p) => d.child(img(ImageSource::from(p.clone())).size_full().object_fit(ObjectFit::Cover)),
        None => d.child(Icon::Music.el().size(px(size * 0.4)).text_color(t.text_faint)),
    }
}

// ======================================================================
// Library panel
// ======================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Songs,
    Albums,
    Artists,
    Genres,
    Playlists,
    Folders,
}

impl Tab {
    const ALL: [Tab; 6] = [Tab::Playlists, Tab::Songs, Tab::Albums, Tab::Artists, Tab::Genres, Tab::Folders];

    fn label(self) -> &'static str {
        match self {
            Tab::Songs => "Songs",
            Tab::Albums => "Albums",
            Tab::Artists => "Artists",
            Tab::Genres => "Genres",
            Tab::Playlists => "Playlists",
            // Music folders the library scans (settings), not folder playlists.
            Tab::Folders => "Sources",
        }
    }

    fn groups(self, lib: &Library) -> &[Group] {
        match self {
            Tab::Albums => &lib.albums,
            Tab::Artists => &lib.artists,
            Tab::Genres => &lib.genres,
            _ => &[],
        }
    }
}

/// What's open in the detail view. Groups are found again by name, so the
/// view survives library re-scans.
#[derive(Debug, Clone, PartialEq)]
enum Detail {
    Group {
        tab: Tab,
        name: String,
        subtitle: String,
    },
    Playlist(PathBuf),
    /// An automatic playlist: everything under this folder.
    Folder(PathBuf),
}

/// One cached list for the current tab + query (re-filtered only when the
/// library, tab or query change, not on every repaint).
#[derive(Default)]
struct ListCache {
    key: Option<(u64, Tab, String)>,
    tracks: Arc<Vec<PathBuf>>,
    groups: Arc<Vec<usize>>,
    /// Folder playlists, rebuilt when the library generation changes.
    folders: Arc<Vec<FolderNode>>,
    folders_gen: Option<u64>,
}

pub struct LibraryPanel {
    store: Entity<PlayerStore>,
    tab: Tab,
    detail: Option<Detail>,
    search: Entity<TextField>,
    query: String,
    cache: ListCache,
    current: Option<PathBuf>,
    /// Tracks waiting for "add to playlist" (shows the picker overlay).
    picker: Option<Vec<PathBuf>>,
    renaming: Option<Entity<TextField>>,
    /// Expanded folders in the folder-playlist tree.
    expanded: std::collections::HashSet<PathBuf>,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

impl LibraryPanel {
    pub fn new(store: Entity<PlayerStore>, cx: &mut Context<Self>) -> Self {
        let status = store.read(cx).status.clone();
        let search = cx.new(|cx| TextField::new("Search", cx));
        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.observe(&status, |this: &mut Self, status, cx| {
                let cur = status.read(cx).current_path.clone();
                if cur != this.current {
                    this.current = cur;
                    cx.notify();
                }
            }),
            cx.subscribe(&search, |this: &mut Self, _, ev: &FieldEvent, cx| match ev {
                FieldEvent::Changed(q) => {
                    this.query = q.clone();
                    this.detail = None;
                    if matches!(this.tab, Tab::Playlists | Tab::Folders) {
                        this.tab = Tab::Songs;
                    }
                    cx.notify();
                }
                FieldEvent::Submit(_) => {
                    // Enter plays the search results.
                    if this.tab == Tab::Songs && !this.cache.tracks.is_empty() {
                        this.store.read(cx).play_paths((*this.cache.tracks).clone(), 0);
                    }
                }
                FieldEvent::Cancel => {}
            }),
        ];
        Self {
            store,
            tab: Tab::Playlists,
            detail: None,
            search,
            query: String::new(),
            cache: ListCache::default(),
            current: None,
            picker: None,
            renaming: None,
            expanded: Default::default(),
            scroll: UniformListScrollHandle::new(),
            _subs: subs,
        }
    }

    fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.detail = None;
        self.renaming = None;
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    fn open(&mut self, detail: Detail, cx: &mut Context<Self>) {
        self.detail = Some(detail);
        self.renaming = None;
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    fn refresh_cache(&mut self, cx: &App) {
        let store = self.store.read(cx);
        let key = (store.generation, self.tab, self.query.clone());
        if self.cache.key.as_ref() == Some(&key) {
            return;
        }
        let lib = &store.library;
        match self.tab {
            Tab::Songs => {
                self.cache.tracks = Arc::new(lib.paths(&lib.search(&self.query)));
            }
            Tab::Albums | Tab::Artists | Tab::Genres => {
                let groups = self.tab.groups(lib);
                let q = self.query.trim().to_lowercase();
                // A group matches by name, or if any of its tracks match.
                let hits: std::collections::HashSet<usize> =
                    if q.is_empty() { Default::default() } else { lib.search(&q).into_iter().collect() };
                self.cache.groups = Arc::new(
                    groups
                        .iter()
                        .enumerate()
                        .filter(|(_, g)| {
                            q.is_empty()
                                || Library::filter_groups(std::slice::from_ref(*g), &q).len() == 1
                                || g.tracks.iter().any(|i| hits.contains(i))
                        })
                        .map(|(i, _)| i)
                        .collect(),
                );
            }
            Tab::Playlists | Tab::Folders => {}
        }
        self.cache.key = Some(key);
    }

    // ---------- rows ----------

    fn track_row(
        &self,
        ix: usize,
        list: &Arc<Vec<PathBuf>>,
        show_art: bool,
        playlist: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let store = self.store.read(cx);
        let path = list[ix].clone();
        let track: Track = store.library.get(&path).cloned().unwrap_or_else(|| Track::from_path(&path));
        let is_current = self.current.as_ref() == Some(&path);
        let missing = store.library.get(&path).is_none();
        let lead = if show_art {
            art_thumb(track.art.as_ref(), 26., cx)
        } else {
            div()
                .w(px(22.))
                .flex_none()
                .text_size(m.text_xs)
                .text_color(t.text_faint)
                .font_family(t.mono_font_family.clone())
                .child(track.track_no.map(|n| n.to_string()).unwrap_or_default())
        };
        let sub =
            if show_art { format!("{} · {}", track.artist, track.album) } else { track.artist.clone() };
        let list_for_click = list.clone();
        let store_e = self.store.clone();
        let p1 = path.clone();
        let p2 = path.clone();
        let p3 = path.clone();
        let s1 = self.store.clone();
        let s2 = self.store.clone();
        let mut actions = div()
            .absolute()
            .right_0()
            .top_0()
            .h_full()
            .flex()
            .items_center()
            .pl(px(6.))
            .bg(t.surface_hover)
            .invisible()
            .group_hover("track-row", |s| s.visible())
            .child(
                tool_button(("tn", ix), Icon::Next, px(11.), false, "Play next", cx)
                    .on_click(move |_, _, cx| s1.read(cx).play_next(vec![p1.clone()])),
            )
            .child(
                tool_button(("tq", ix), Icon::Plus, px(11.), false, "Add to queue", cx)
                    .on_click(move |_, _, cx| s2.read(cx).enqueue(vec![p2.clone()])),
            )
            .child(tool_button(("tp", ix), Icon::Layout, px(11.), false, "Add to playlist…", cx).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.picker = Some(vec![p3.clone()]);
                    cx.notify();
                }),
            ));
        if let Some(pl) = playlist {
            actions = actions.child(
                tool_button(("tr", ix), Icon::Close, px(11.), false, "Remove from playlist", cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let store = this.store.clone();
                        store.update(cx, |s, cx| {
                            if let Some(i) = s.playlists.iter().position(|p| p.file == pl) {
                                s.remove_from_playlist(i, ix, cx);
                            }
                        });
                    }),
                ),
            );
        }
        div()
            .id(("track", ix))
            .group("track-row")
            .relative()
            .h(px(TRACK_ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .rounded(m.radius_small)
            .cursor_pointer()
            .hover(|s| s.bg(t.surface_hover))
            .when(is_current, |d| d.bg(t.accent.opacity(0.12)))
            .on_click(move |_, _, cx| store_e.read(cx).play_paths((*list_for_click).clone(), ix))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(m.text_sm)
                            .text_color(if is_current {
                                t.accent
                            } else if missing {
                                t.text_faint
                            } else {
                                t.text
                            })
                            .when(is_current, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .when(is_current, |d| d.child(Icon::Wave.el().size(px(11.)).text_color(t.accent)))
                            .child(div().truncate().child(track.title.clone())),
                    )
                    .child(div().text_size(m.text_xs).text_color(t.text_muted).truncate().child(sub)),
            )
            .child(
                mono(if track.duration_ms > 0 { format::clock(track.duration()) } else { String::new() }, cx)
                    .text_size(m.text_xs)
                    .text_color(t.text_faint),
            )
            .child(actions)
            .into_any_element()
    }

    fn group_row(&self, ix: usize, gi: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let tab = self.tab;
        let lib = self.store.read(cx).library.clone();
        let Some(g) = tab.groups(&lib).get(gi) else { return div().into_any_element() };
        let sub = match tab {
            Tab::Albums => {
                let mut parts = vec![g.subtitle.clone()];
                if let Some(y) = g.year {
                    parts.push(y.to_string());
                }
                parts.push(plural(g.tracks.len(), "song"));
                parts.join(" · ")
            }
            _ => format!("{} · {}", g.subtitle, plural(g.tracks.len(), "song")),
        };
        let detail = Detail::Group { tab, name: g.name.clone(), subtitle: g.subtitle.clone() };
        let tracks = g.tracks.clone();
        let store = self.store.clone();
        let current_here =
            self.current.as_ref().and_then(|c| lib.position(c)).is_some_and(|p| g.tracks.contains(&p));
        div()
            .id(("group", ix))
            .group("group-row")
            .relative()
            .h(px(GROUP_ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(6.))
            .rounded(m.radius_small)
            .cursor_pointer()
            .hover(|s| s.bg(t.surface_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.open(detail.clone(), cx)))
            .child(art_thumb(g.art.as_ref(), 36., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(m.text_sm)
                            .text_color(if current_here { t.accent } else { t.text })
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(g.name.clone()),
                    )
                    .child(div().text_size(m.text_xs).text_color(t.text_muted).truncate().child(sub)),
            )
            .child(
                div().invisible().group_hover("group-row", |s| s.visible()).child(
                    tool_button(("gplay", ix), Icon::Play, px(13.), false, "Play", cx)
                        .on_click(move |_, _, cx| store.read(cx).play_tracks(&tracks, 0)),
                ),
            )
            .into_any_element()
    }

    // ---------- sections ----------

    fn header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let store = self.store.read(cx);
        let status: SharedString = match &store.scan {
            ScanState::Scanning { done, total } if *total > 0 => format!("Scanning {done}/{total}").into(),
            ScanState::Scanning { .. } | ScanState::Starting if store.library.tracks.is_empty() => {
                "Scanning…".into()
            }
            _ => format!(
                "{} · {}",
                plural(store.library.tracks.len(), "song"),
                plural(store.library.albums.len(), "album")
            )
            .into(),
        };
        let mut tabs = div().flex().items_center().gap(px(2.)).flex_wrap();
        for tab in Tab::ALL {
            let active = tab == self.tab && self.detail.is_none();
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("tab-{}", tab.label())))
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(m.radius_small)
                    .text_size(m.text_sm)
                    .cursor_pointer()
                    .text_color(if active { t.text } else { t.text_muted })
                    .when(active, |d| d.bg(t.surface_hover).font_weight(FontWeight::MEDIUM))
                    .hover(|s| s.text_color(t.text))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                    .child(tab.label()),
            );
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().overflow_hidden().child(tabs))
            .child(div().text_size(m.text_xs).text_color(t.text_faint).whitespace_nowrap().child(status))
            .child(div().w(px(150.)).flex_none().child(self.search.clone()))
            .into_any_element()
    }

    fn songs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let list = self.cache.tracks.clone();
        if list.is_empty() {
            return self.empty_state(cx);
        }
        uniform_list(
            "songs",
            list.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range.map(|ix| this.track_row(ix, &list, true, None, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.scroll.clone())
        .size_full()
        .into_any_element()
    }

    fn groups(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let groups = self.cache.groups.clone();
        if groups.is_empty() {
            return self.empty_state(cx);
        }
        uniform_list(
            SharedString::from(format!("groups-{}", self.tab.label())),
            groups.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range.map(|ix| this.group_row(ix, groups[ix], cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.scroll.clone())
        .size_full()
        .into_any_element()
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        if !self.query.trim().is_empty() {
            return unavailable(format!("Nothing matches “{}”", self.query.trim()), cx).into_any_element();
        }
        if !matches!(store.scan, ScanState::Idle) {
            return unavailable("Scanning your music…", cx).into_any_element();
        }
        let dirs = if store.dirs.is_empty() {
            "No music folder found".to_string()
        } else {
            format!(
                "No music found in {}",
                store.dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")
            )
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(unavailable(dirs, cx).size_auto())
            .child(
                text_button("empty-add", Some(Icon::Plus), "Add folder…", true, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))),
            )
            .into_any_element()
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add to library".into()),
        });
        let store = self.store.clone();
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                store.update(cx, |s, cx| s.add_music_dirs(paths, cx)).ok();
            }
        })
        .detach();
    }

    fn folders(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let store = self.store.read(cx);
        let mut list = div().flex().flex_col().gap(px(2.));
        for (i, d) in store.dirs.clone().into_iter().enumerate() {
            let dd = d.clone();
            list = list.child(
                div()
                    .id(("dir", i))
                    .group("dir-row")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(6.))
                    .h(px(28.))
                    .rounded(m.radius_small)
                    .hover(|s| s.bg(t.surface_hover))
                    .child(Icon::Disk.el().size(px(13.)).text_color(t.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(m.text_sm)
                            .child(d.display().to_string()),
                    )
                    .child(
                        div().invisible().group_hover("dir-row", |s| s.visible()).child(
                            tool_button(("rmdir", i), Icon::Close, px(11.), false, "Remove from library", cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.remove_music_dir(&dd, cx));
                                })),
                        ),
                    ),
            );
        }
        let lib = &store.library;
        div()
            .id("folders")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(list)
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        text_button("add-dir", Some(Icon::Plus), "Add folder…", true, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))),
                    )
                    .child(
                        text_button("rescan", Some(Icon::Repeat), "Rescan", false, cx).on_click(
                            cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.rescan(cx))),
                        ),
                    ),
            )
            .child(div().text_size(m.text_xs).text_color(t.text_faint).child(format!(
                "{} · {} · {} artists · {}. New and removed files are picked up automatically.",
                plural(lib.tracks.len(), "song"),
                plural(lib.albums.len(), "album"),
                lib.artists.len(),
                minutes(lib.total_duration())
            )))
            .into_any_element()
    }

    fn folder_nodes(&mut self, cx: &App) -> Arc<Vec<FolderNode>> {
        let store = self.store.read(cx);
        if self.cache.folders_gen != Some(store.generation) {
            let lib = &store.library;
            self.cache.folders =
                Arc::new(folder_playlists(lib.tracks.iter().map(|t| t.path.as_path()), &store.dirs));
            self.cache.folders_gen = Some(store.generation);
        }
        self.cache.folders.clone()
    }

    /// Folder playlists as a collapsible tree (termusic style).
    fn folder_section(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let t = cx.theme().clone();
        let m = t.metrics();
        let nodes = self.folder_nodes(cx);
        let mut list = div().flex().flex_col();
        // A node is shown when every ancestor folder in the tree is expanded.
        let mut hidden_below: Option<usize> = None;
        for (i, n) in nodes.iter().enumerate() {
            if let Some(d) = hidden_below {
                if n.depth > d {
                    continue;
                }
                hidden_below = None;
            }
            let open = self.expanded.contains(&n.path);
            if n.has_children && !open {
                hidden_below = Some(n.depth);
            }
            let path = n.path.clone();
            let toggle_path = n.path.clone();
            let tracks = n.tracks.clone();
            let s = self.store.clone();
            let chevron = if n.has_children {
                div()
                    .id(("fold", i))
                    .w(px(14.))
                    .flex_none()
                    .text_size(m.text_xs)
                    .text_color(t.text_faint)
                    .cursor_pointer()
                    .child(if open { "▾" } else { "▸" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.expanded.remove(&toggle_path) {
                            this.expanded.insert(toggle_path.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                div().w(px(14.)).flex_none().into_any_element()
            };
            list = list.child(
                div()
                    .id(("folder", i))
                    .group("folder-row")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(6. + 16. * n.depth as f32))
                    .pr(px(6.))
                    .h(px(30.))
                    .rounded(m.radius_small)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(Detail::Folder(path.clone()), cx)))
                    .child(chevron)
                    .child(Icon::Disk.el().size(px(13.)).text_color(t.text_muted))
                    .child(div().flex_1().min_w_0().truncate().text_size(m.text_sm).child(n.name.clone()))
                    .child(
                        div()
                            .text_size(m.text_xs)
                            .text_color(t.text_faint)
                            .child(plural(n.tracks.len(), "song")),
                    )
                    .child(
                        div().invisible().group_hover("folder-row", |s| s.visible()).child(
                            tool_button(("fplay", i), Icon::Play, px(12.), false, "Play folder", cx)
                                .on_click(move |_, _, cx| s.read(cx).play_paths(tracks.clone(), 0)),
                        ),
                    ),
            );
        }
        let heading =
            |text: &'static str| div().pt(px(4.)).text_size(m.text_xs).text_color(t.text_faint).child(text);
        let mut section = div().flex().flex_col().gap(px(2.)).child(heading("FOLDERS"));
        if nodes.is_empty() {
            section = section.child(
                div()
                    .py(px(6.))
                    .text_size(m.text_sm)
                    .text_color(t.text_faint)
                    .child("Folders inside your music folders show up here as playlists."),
            );
        }
        section.child(list).child(heading("YOUR PLAYLISTS"))
    }

    fn playlists(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let folders = self.folder_section(cx);
        let t = cx.theme().clone();
        let m = t.metrics();
        let store = self.store.read(cx);
        let queue_len = store.status.read(cx).queue.items.len();
        let mut list = div().flex().flex_col();
        for (i, p) in store.playlists.iter().enumerate() {
            let file = p.file.clone();
            let tracks = p.tracks.clone();
            let s = self.store.clone();
            list = list.child(
                div()
                    .id(("pl", i))
                    .group("pl-row")
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(6.))
                    .h(px(36.))
                    .rounded(m.radius_small)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.surface_hover))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open(Detail::Playlist(file.clone()), cx)),
                    )
                    .child(Icon::Layout.el().size(px(14.)).text_color(t.text_muted))
                    .child(div().flex_1().min_w_0().truncate().text_size(m.text_sm).child(p.name.clone()))
                    .child(
                        div()
                            .text_size(m.text_xs)
                            .text_color(t.text_faint)
                            .child(plural(p.tracks.len(), "song")),
                    )
                    .child(
                        div().invisible().group_hover("pl-row", |s| s.visible()).child(
                            tool_button(("plplay", i), Icon::Play, px(12.), false, "Play", cx)
                                .on_click(move |_, _, cx| s.read(cx).play_paths(tracks.clone(), 0)),
                        ),
                    ),
            );
        }
        if store.playlists.is_empty() {
            list = list.child(
                div()
                    .py(px(12.))
                    .text_size(m.text_sm)
                    .text_color(t.text_faint)
                    .child("No playlists yet. Use “Add to playlist” on any song or album."),
            );
        }
        div()
            .id("playlists")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(folders)
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(text_button("new-pl", Some(Icon::Plus), "New playlist", true, cx).on_click(
                        cx.listener(|this, _, window, cx| {
                            let idx = this
                                .store
                                .update(cx, |s, cx| s.create_playlist("New playlist", Vec::new(), cx));
                            this.open_playlist_renaming(idx, window, cx);
                        }),
                    ))
                    .when(queue_len > 0, |d| {
                        d.child(text_button("save-q", None, "Save queue as playlist", false, cx).on_click(
                            cx.listener(|this, _, window, cx| {
                                let items = this.store.read(cx).status.read(cx).queue.items.clone();
                                let idx =
                                    this.store.update(cx, |s, cx| s.create_playlist("Queue", items, cx));
                                this.open_playlist_renaming(idx, window, cx);
                            }),
                        ))
                    }),
            )
            .child(list)
            .into_any_element()
    }

    fn open_playlist_renaming(&mut self, idx: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = idx.and_then(|i| self.store.read(cx).playlists.get(i)).map(|p| p.file.clone())
        else {
            return;
        };
        self.tab = Tab::Playlists;
        self.open(Detail::Playlist(file), cx);
        self.start_rename(window, cx);
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Detail::Playlist(file)) = &self.detail else { return };
        let Some(name) =
            self.store.read(cx).playlists.iter().find(|p| &p.file == file).map(|p| p.name.clone())
        else {
            return;
        };
        let field = cx.new(|cx| TextField::new("Playlist name", cx).with_text(name));
        let file = file.clone();
        cx.subscribe(&field, move |this: &mut Self, _, ev: &FieldEvent, cx| match ev {
            FieldEvent::Submit(name) => {
                let name = name.trim().to_string();
                if !name.is_empty() {
                    let new_file = this.store.update(cx, |s, cx| {
                        let i = s.playlists.iter().position(|p| p.file == file)?;
                        let ni = s.rename_playlist(i, &name, cx)?;
                        s.playlists.get(ni).map(|p| p.file.clone())
                    });
                    if let Some(f) = new_file {
                        this.detail = Some(Detail::Playlist(f));
                    }
                }
                this.renaming = None;
                cx.notify();
            }
            FieldEvent::Cancel => {
                this.renaming = None;
                cx.notify();
            }
            FieldEvent::Changed(_) => {}
        })
        .detach();
        let focus = field.read(cx).focus_handle(cx);
        window.focus(&focus);
        self.renaming = Some(field);
        cx.notify();
    }

    /// Header + track list for an album/artist/genre/playlist.
    fn detail_view(&mut self, detail: Detail, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let store = self.store.read(cx);
        let lib = store.library.clone();
        let (title, sub, art, tracks, playlist): (
            String,
            String,
            Option<PathBuf>,
            Vec<PathBuf>,
            Option<PathBuf>,
        ) = match &detail {
            Detail::Group { tab, name, subtitle } => {
                let Some(g) = tab.groups(&lib).iter().find(|g| &g.name == name && &g.subtitle == subtitle)
                else {
                    self.detail = None;
                    return div().into_any_element();
                };
                let mut parts = vec![g.subtitle.clone()];
                if let (Tab::Albums, Some(y)) = (tab, g.year) {
                    parts.push(y.to_string());
                }
                parts.push(plural(g.tracks.len(), "song"));
                parts.push(minutes(g.duration));
                (g.name.clone(), parts.join(" · "), g.art.clone(), lib.paths(&g.tracks), None)
            }
            Detail::Folder(dir) => {
                let nodes = self.cache.folders.clone();
                let Some(n) = nodes.iter().find(|n| &n.path == dir) else {
                    self.detail = None;
                    return div().into_any_element();
                };
                let dur: Duration = n.tracks.iter().filter_map(|t| lib.get(t)).map(Track::duration).sum();
                let art = n.tracks.iter().find_map(|t| lib.get(t).and_then(|t| t.art.clone()));
                (
                    n.name.clone(),
                    format!("Folder · {} · {}", plural(n.tracks.len(), "song"), minutes(dur)),
                    art,
                    n.tracks.clone(),
                    None,
                )
            }
            Detail::Playlist(file) => {
                let Some(p) = store.playlists.iter().find(|p| &p.file == file) else {
                    self.detail = None;
                    return div().into_any_element();
                };
                let dur: Duration = p.tracks.iter().filter_map(|t| lib.get(t)).map(Track::duration).sum();
                let art = p.tracks.iter().find_map(|t| lib.get(t).and_then(|t| t.art.clone()));
                (
                    p.name.clone(),
                    format!("Playlist · {} · {}", plural(p.tracks.len(), "song"), minutes(dur)),
                    art,
                    p.tracks.clone(),
                    Some(p.file.clone()),
                )
            }
        };
        let is_album = matches!(detail, Detail::Group { tab: Tab::Albums, .. });
        let list = Arc::new(tracks);
        let status = store.status.read(cx).clone();

        let (s1, s2, s3, s4) =
            (self.store.clone(), self.store.clone(), self.store.clone(), self.store.clone());
        let (l1, l2, l3, l4, l5) = (list.clone(), list.clone(), list.clone(), list.clone(), list.clone());
        let mut actions = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .child(
                text_button("d-play", Some(Icon::Play), "Play", true, cx)
                    .on_click(move |_, _, cx| s1.read(cx).play_paths((*l1).clone(), 0)),
            )
            .child(text_button("d-shuffle", Some(Icon::Shuffle), "Shuffle", false, cx).on_click(
                move |_, _, cx| {
                    let s = s2.read(cx);
                    if !status.queue.shuffle {
                        s.command(PlayerCommand::ToggleShuffle);
                    }
                    let start = (std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .subsec_nanos() as usize)
                        % l2.len().max(1);
                    s.play_paths((*l2).clone(), start);
                },
            ))
            .child(
                text_button("d-next", Some(Icon::Next), "Play next", false, cx)
                    .on_click(move |_, _, cx| s3.read(cx).play_next((*l3).clone())),
            )
            .child(
                text_button("d-queue", Some(Icon::Plus), "Queue", false, cx)
                    .on_click(move |_, _, cx| s4.read(cx).enqueue((*l4).clone())),
            );
        if playlist.is_none() {
            actions = actions.child(
                text_button("d-pl", Some(Icon::Layout), "Add to playlist", false, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.picker = Some((*l5).clone());
                        cx.notify();
                    },
                )),
            );
        } else {
            let file = playlist.clone().unwrap();
            actions = actions
                .child(
                    text_button("d-rename", None, "Rename", false, cx)
                        .on_click(cx.listener(|this, _, window, cx| this.start_rename(window, cx))),
                )
                .child(text_button("d-delete", Some(Icon::Close), "Delete", false, cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let f = file.clone();
                        this.store.update(cx, |s, cx| {
                            if let Some(i) = s.playlists.iter().position(|p| p.file == f) {
                                s.delete_playlist(i, cx);
                            }
                        });
                        this.detail = None;
                        cx.notify();
                    }),
                ));
        }

        let title_el = match &self.renaming {
            Some(field) => div().w(px(220.)).child(field.clone()).into_any_element(),
            None => div()
                .text_size(m.text_lg)
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(title)
                .into_any_element(),
        };

        let header = div()
            .flex()
            .gap(px(10.))
            .items_start()
            .child(tool_button("back", Icon::Previous, px(12.), false, "Back", cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.detail = None;
                    this.renaming = None;
                    cx.notify();
                },
            )))
            .child(art_thumb(art.as_ref(), 64., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(title_el)
                    .child(div().text_size(m.text_xs).text_color(t.text_muted).truncate().child(sub))
                    .child(actions),
            );

        let body = if list.is_empty() {
            unavailable("Empty. Add songs with “Add to playlist”.", cx).into_any_element()
        } else {
            let pl = playlist.clone();
            let l = list.clone();
            uniform_list(
                "detail-tracks",
                l.len(),
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    range.map(|ix| this.track_row(ix, &l, !is_album, pl.clone(), cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(self.scroll.clone())
            .size_full()
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// "Add to playlist" picker overlay.
    fn picker(&mut self, tracks: Vec<PathBuf>, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let names: Vec<(usize, String)> =
            self.store.read(cx).playlists.iter().enumerate().map(|(i, p)| (i, p.name.clone())).collect();
        let mut menu = div().id("picker-list").max_h(px(220.)).overflow_y_scroll().flex().flex_col();
        let item = |id: (&'static str, usize), label: String, cx: &App| {
            let t = cx.theme();
            div()
                .id(id)
                .px(px(8.))
                .py(px(4.))
                .rounded(t.metrics().radius_small)
                .text_size(t.metrics().text_sm)
                .cursor_pointer()
                .hover(|s| s.bg(t.surface_hover))
                .truncate()
                .child(label)
        };
        let tr = tracks.clone();
        menu = menu.child(item(("pick-new", 0), "＋ New playlist".into(), cx).on_click(cx.listener(
            move |this, _, window, cx| {
                let lib = this.store.read(cx).library.clone();
                // Name it after the album/artist when all tracks share one.
                let first = tr.first().and_then(|p| lib.get(p));
                let name = match first {
                    Some(f)
                        if tr.len() > 1
                            && tr.iter().all(|p| lib.get(p).is_some_and(|t| t.album == f.album)) =>
                    {
                        f.album.clone()
                    }
                    Some(f) if tr.len() == 1 => f.title.clone(),
                    _ => "New playlist".into(),
                };
                let idx = this.store.update(cx, |s, cx| s.create_playlist(&name, tr.clone(), cx));
                this.picker = None;
                this.open_playlist_renaming(idx, window, cx);
            },
        )));
        for (i, name) in names {
            let tr = tracks.clone();
            menu = menu.child(item(("pick", i), name, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |s, cx| s.add_to_playlist(i, tr.clone(), cx));
                this.picker = None;
                cx.notify();
            })));
        }
        div()
            .id("picker-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.background.opacity(0.5))
            .on_click(cx.listener(|this, _, _, cx| {
                this.picker = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("picker")
                    .w(px(220.))
                    .p(px(6.))
                    .rounded(m.radius)
                    .bg(t.surface_raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px(px(8.))
                            .pb(px(4.))
                            .text_size(m.text_xs)
                            .text_color(t.text_faint)
                            .child(format!("Add {} to…", plural(tracks.len(), "song"))),
                    )
                    .child(menu),
            )
            .into_any_element()
    }
}

impl Render for LibraryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_cache(cx);
        let body = match (self.detail.clone(), self.tab) {
            (Some(d), _) => self.detail_view(d, cx),
            (None, Tab::Songs) => self.songs(cx),
            (None, Tab::Albums | Tab::Artists | Tab::Genres) => self.groups(cx),
            (None, Tab::Playlists) => self.playlists(cx),
            (None, Tab::Folders) => self.folders(cx),
        };
        let header = self.header(cx);
        let picker = self.picker.clone().map(|tracks| self.picker(tracks, cx));
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .children(picker)
    }
}

// ======================================================================
// Queue panel
// ======================================================================

pub struct QueuePanel {
    store: Entity<PlayerStore>,
    status: Entity<EngineStatus>,
    scroll: UniformListScrollHandle,
    last_current: Option<usize>,
}

impl QueuePanel {
    pub fn new(store: Entity<PlayerStore>, cx: &mut Context<Self>) -> Self {
        let status = store.read(cx).status.clone();
        // Only re-render when the queue itself or the current track changes,
        // not on every position tick.
        cx.observe(&status, |this: &mut Self, status, cx| {
            let s = status.read(cx);
            let cur = s.queue.current;
            if cur != this.last_current {
                this.last_current = cur;
                if let Some(c) = cur {
                    let row = if s.queue.shuffle { 0 } else { c };
                    this.scroll.scroll_to_item(row, gpui::ScrollStrategy::Top);
                }
            }
            cx.notify();
        })
        .detach();
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store, status, scroll: UniformListScrollHandle::new(), last_current: None }
    }

    /// Item indices in display order: list order, or play order when shuffled.
    fn rows(status: &EngineStatus) -> Vec<usize> {
        if status.queue.shuffle {
            status.queue.play_order.clone()
        } else {
            (0..status.queue.items.len()).collect()
        }
    }

    fn row(&self, ix: usize, item: usize, n: usize, shuffled: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let status = self.status.read(cx);
        let Some(path) = status.queue.items.get(item).cloned() else { return div().into_any_element() };
        let is_current = status.queue.current == Some(item);
        let lib = self.store.read(cx).library.clone();
        let track = lib.get(&path).cloned().unwrap_or_else(|| Track::from_path(&path));
        let (s1, s2, s3, s4) =
            (self.store.clone(), self.store.clone(), self.store.clone(), self.store.clone());
        let mut actions = div()
            .absolute()
            .right_0()
            .top_0()
            .h_full()
            .flex()
            .items_center()
            .bg(t.surface_hover)
            .pl(px(4.))
            .invisible()
            .group_hover("queue-row", |s| s.visible());
        if !shuffled {
            if item > 0 {
                actions = actions.child(text_button(("qup", ix), None, "↑", false, cx).on_click(
                    move |_, _, cx| s1.read(cx).send(EngineMsg::Move { from: item, to: item - 1 }),
                ));
            }
            if item + 1 < n {
                actions = actions.child(text_button(("qdown", ix), None, "↓", false, cx).on_click(
                    move |_, _, cx| s2.read(cx).send(EngineMsg::Move { from: item, to: item + 1 }),
                ));
            }
        }
        actions = actions.child(
            tool_button(("qrm", ix), Icon::Close, px(11.), false, "Remove", cx)
                .on_click(move |_, _, cx| s3.read(cx).send(EngineMsg::Remove(item))),
        );
        div()
            .id(("q", ix))
            .group("queue-row")
            .relative()
            .h(px(TRACK_ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .rounded(m.radius_small)
            .cursor_pointer()
            .hover(|s| s.bg(t.surface_hover))
            .when(is_current, |d| d.bg(t.accent.opacity(0.12)))
            .on_click(move |_, _, cx| s4.read(cx).send(EngineMsg::Jump(item)))
            .child(art_thumb(track.art.as_ref(), 26., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(m.text_sm)
                            .truncate()
                            .text_color(if is_current { t.accent } else { t.text })
                            .when(is_current, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(track.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(m.text_xs)
                            .text_color(t.text_muted)
                            .truncate()
                            .child(track.artist.clone()),
                    ),
            )
            .child(
                mono(if track.duration_ms > 0 { format::clock(track.duration()) } else { String::new() }, cx)
                    .text_size(m.text_xs)
                    .text_color(t.text_faint),
            )
            .child(actions)
            .into_any_element()
    }
}

impl Render for QueuePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let m = t.metrics();
        let status = self.status.read(cx).clone();
        let lib = self.store.read(cx).library.clone();
        let rows = Arc::new(Self::rows(&status));
        let n = status.queue.items.len();
        if n == 0 {
            return unavailable("Queue is empty. Play an album or add songs from the Library.", cx)
                .into_any_element();
        }
        let remaining: Duration = status
            .queue
            .play_order
            .iter()
            .filter_map(|&i| status.queue.items.get(i))
            .filter_map(|p| lib.get(p))
            .map(Track::duration)
            .sum();
        let repeat = status.now.as_ref().map(|n| n.repeat).unwrap_or_default();
        let shuffled = status.queue.shuffle;
        let store = self.store.clone();
        let header = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(m.text_xs)
                    .text_color(t.text_faint)
                    .truncate()
                    .child(format!("{} · {} left", plural(n, "song"), minutes(remaining))),
            )
            .child(
                tool_button(
                    "q-shuffle",
                    Icon::Shuffle,
                    px(12.),
                    shuffled,
                    if shuffled { "Shuffle on" } else { "Shuffle off" },
                    cx,
                )
                .on_click({
                    let s = store.clone();
                    move |_, _, cx| s.read(cx).command(PlayerCommand::ToggleShuffle)
                }),
            )
            .child(
                tool_button(
                    "q-repeat",
                    Icon::Repeat,
                    px(12.),
                    repeat != vantage_core::bus::RepeatMode::Off,
                    repeat_label(repeat),
                    cx,
                )
                .on_click({
                    let s = store.clone();
                    move |_, _, cx| s.read(cx).command(PlayerCommand::CycleRepeat)
                }),
            )
            .child(
                tool_button("q-clear", Icon::Close, px(12.), false, "Clear queue", cx)
                    .on_click(move |_, _, cx| store.read(cx).send(EngineMsg::ClearQueue)),
            );
        let list = uniform_list(
            "queue",
            rows.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range.map(|ix| this.row(ix, rows[ix], n, shuffled, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(self.scroll.clone())
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(header)
            .child(div().flex_1().min_h_0().child(list))
            .into_any_element()
    }
}
