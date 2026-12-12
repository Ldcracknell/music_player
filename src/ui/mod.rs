pub mod components;
pub mod icons;
pub mod player_bar;
pub mod right_panel;
pub mod sidebar;
pub mod theme;
pub mod views;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseMoveEvent, NavigationDirection, ParentElement, Pixels, Render, ScrollHandle,
    Styled, Task, UniformListScrollHandle, Window, div,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::BackendHandle;
use crate::model::{
    Album, Artist, BackendCommand, BackendEvent, ChartsFeed, ContainerKind, DetailContent,
    EngineStatus, HomeFeed, NewReleasesFeed, PlaybackSnapshot, Playlist, SearchResults, Track,
    TrackLyrics, artwork_cache_key,
};
use crate::ui::player_bar::render_player_bar;
use crate::ui::right_panel::render_right_panel;
use crate::ui::sidebar::render_sidebar;
use crate::ui::theme::{BG_WINDOW, TEXT_PRIMARY, c};
use crate::ui::views::render_main_area;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailKey {
    Album {
        id: String,
        is_library: bool,
        title: String,
    },
    Playlist {
        id: String,
        is_library: bool,
        title: String,
    },
    Artist {
        id: String,
        is_library: bool,
        title: String,
    },
}

impl DetailKey {
    pub fn request_id(&self) -> String {
        match self {
            Self::Album { id, .. } => format!("album:{id}"),
            Self::Playlist { id, .. } => format!("playlist:{id}"),
            Self::Artist { id, .. } => format!("artist:{id}"),
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Album { title, .. }
            | Self::Playlist { title, .. }
            | Self::Artist { title, .. } => title,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavRoute {
    Home,
    NewReleases,
    Charts,
    Search,
    LibrarySongs,
    LibraryAlbums,
    LibraryArtists,
    Detail(DetailKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanelMode {
    Queue,
    Lyrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusedInput {
    None,
    CatalogSearch,
    LibraryFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveDrag {
    None,
    Volume,
    Seek,
}

pub struct AppleMusicApp {
    pub focus_handle: FocusHandle,
    pub cmd_tx: UnboundedSender<BackendCommand>,
    pub engine_status: EngineStatus,
    pub is_authorized: bool,
    pub storefront_id: String,
    pub playback: PlaybackSnapshot,
    pub last_time_sync: Instant,

    pub home: HomeFeed,
    pub new_releases: NewReleasesFeed,
    pub charts: ChartsFeed,
    pub search_results: Option<SearchResults>,
    pub search_loading: bool,

    pub library_songs: Vec<Track>,
    pub library_albums: Vec<Album>,
    pub library_artists: Vec<Artist>,
    pub library_playlists: Vec<Playlist>,
    pub filtered_song_indices: Vec<usize>,
    pub filtered_album_indices: Vec<usize>,
    pub filtered_artist_indices: Vec<usize>,

    pub details_cache: HashMap<String, DetailContent>,
    pub lyrics_by_track: HashMap<String, TrackLyrics>,
    pub artwork_paths: HashMap<String, PathBuf>,
    pub artwork_requested: HashSet<String>,

    pub nav_stack: Vec<NavRoute>,
    pub forward_stack: Vec<NavRoute>,
    pub active_route: NavRoute,
    pub right_panel: Option<RightPanelMode>,
    pub focused_input: FocusedInput,
    pub search_query: String,
    pub library_filter: String,
    pub saved_unmuted_volume: f64,
    pub notification: Option<(String, bool, Instant)>,

    pub songs_scroll_handle: UniformListScrollHandle,
    pub detail_scroll_handle: UniformListScrollHandle,
    pub lyrics_scroll_handle: ScrollHandle,
    pub seek_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub volume_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub active_drag: ActiveDrag,
    pub seek_drag_secs: Option<f64>,
    pub last_sent_volume: f64,

    _tasks: Vec<Task<()>>,
}

impl Focusable for AppleMusicApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AppleMusicApp {
    pub fn new(backend: BackendHandle, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let event_rx = backend.event_rx;

        let event_task = cx.spawn(async move |this, cx| {
            while let Ok(ev) = event_rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.handle_backend_event(ev, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        let tick_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let res = this.update(cx, |app, cx| {
                    let mut should_notify = false;
                    if app.playback.state.is_playing() {
                        should_notify = true;
                    }
                    if let Some((_, _, set_at)) = &app.notification
                        && set_at.elapsed() >= Duration::from_secs(4)
                    {
                        app.notification = None;
                        should_notify = true;
                    }
                    if should_notify {
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        });

        Self {
            focus_handle,
            cmd_tx: backend.cmd_tx,
            engine_status: EngineStatus::Starting,
            is_authorized: false,
            storefront_id: "us".to_string(),
            playback: PlaybackSnapshot::default(),
            last_time_sync: Instant::now(),
            home: HomeFeed::default(),
            new_releases: NewReleasesFeed::default(),
            charts: ChartsFeed::default(),
            search_results: None,
            search_loading: false,
            library_songs: Vec::new(),
            library_albums: Vec::new(),
            library_artists: Vec::new(),
            library_playlists: Vec::new(),
            filtered_song_indices: Vec::new(),
            filtered_album_indices: Vec::new(),
            filtered_artist_indices: Vec::new(),
            details_cache: HashMap::new(),
            lyrics_by_track: HashMap::new(),
            artwork_paths: HashMap::new(),
            artwork_requested: HashSet::new(),
            nav_stack: Vec::new(),
            forward_stack: Vec::new(),
            active_route: NavRoute::Home,
            right_panel: None,
            focused_input: FocusedInput::None,
            search_query: String::new(),
            library_filter: String::new(),
            saved_unmuted_volume: 0.75,
            notification: None,
            songs_scroll_handle: UniformListScrollHandle::default(),
            detail_scroll_handle: UniformListScrollHandle::default(),
            lyrics_scroll_handle: ScrollHandle::default(),
            seek_bar_bounds: Rc::new(Cell::new(Bounds::default())),
            volume_bar_bounds: Rc::new(Cell::new(Bounds::default())),
            active_drag: ActiveDrag::None,
            seek_drag_secs: None,
            last_sent_volume: 0.75,
            _tasks: vec![event_task, tick_task],
        }
    }

    fn handle_backend_event(&mut self, ev: BackendEvent, cx: &mut Context<Self>) {
        match ev {
            BackendEvent::EngineStatus(status) => {
                self.engine_status = status;
            }
            BackendEvent::AuthChanged {
                is_authorized,
                storefront_id,
            } => {
                self.is_authorized = is_authorized;
                self.storefront_id = storefront_id;
            }
            BackendEvent::PlaybackUpdated(mut snap) => {
                if self.active_drag == ActiveDrag::Volume {
                    snap.volume = self.playback.volume;
                } else if snap.volume > 0.01 {
                    self.saved_unmuted_volume = snap.volume;
                }
                self.playback = snap;
                self.last_time_sync = Instant::now();
            }
            BackendEvent::PlaybackTimeUpdated {
                current_time_secs,
                duration_secs,
            } => {
                self.playback.current_time_secs = current_time_secs;
                if duration_secs > 0.0 {
                    self.playback.duration_secs = duration_secs;
                }
                self.last_time_sync = Instant::now();
            }
            BackendEvent::HomeLoaded(home) => {
                self.home = home;
            }
            BackendEvent::NewReleasesLoaded(feed) => {
                self.new_releases = feed;
            }
            BackendEvent::ChartsLoaded(charts) => {
                self.charts = charts;
            }
            BackendEvent::SearchCompleted(res) => {
                self.search_loading = false;
                self.search_results = Some(res);
            }
            BackendEvent::LibrarySongsLoaded(songs) => {
                self.library_songs = songs;
                self.recompute_library_filters();
            }
            BackendEvent::LibraryAlbumsLoaded(albums) => {
                self.library_albums = albums;
                self.recompute_library_filters();
            }
            BackendEvent::LibraryArtistsLoaded(artists) => {
                self.library_artists = artists;
                self.recompute_library_filters();
            }
            BackendEvent::LibraryPlaylistsLoaded(playlists) => {
                self.library_playlists = playlists;
            }
            BackendEvent::DetailLoaded { request_id, detail } => {
                self.details_cache.insert(request_id, detail);
            }
            BackendEvent::LyricsLoaded(lyrics) => {
                self.lyrics_by_track.insert(lyrics.track_id.clone(), lyrics);
            }
            BackendEvent::ArtworkReady { cache_key, path } => {
                self.artwork_paths.insert(cache_key, path);
            }
            BackendEvent::Notification { message, is_error } => {
                self.notification = Some((message, is_error, Instant::now()));
            }
            BackendEvent::RaiseWindowRequested => {
                cx.activate(true);
            }
        }
        cx.notify();
    }

    pub fn set_notification(&mut self, msg: &str, is_error: bool, cx: &mut Context<Self>) {
        self.notification = Some((msg.to_string(), is_error, Instant::now()));
        cx.notify();
    }

    pub fn artwork_for(&mut self, url: Option<&str>, size: u32) -> Option<PathBuf> {
        let url = url?.trim();
        if url.is_empty() {
            return None;
        }
        let key = artwork_cache_key(url, size);
        if let Some(path) = self.artwork_paths.get(&key) {
            return Some(path.clone());
        }
        if self.artwork_requested.insert(key) {
            let _ = self.cmd_tx.send(BackendCommand::RequestArtwork {
                url: url.to_string(),
                size,
            });
        }
        None
    }

    pub fn current_playback_secs(&self) -> f64 {
        let base = self.playback.current_time_secs;
        let dur = self.playback.duration_secs;
        let val = if self.playback.state.is_playing() {
            base + self.last_time_sync.elapsed().as_secs_f64()
        } else {
            base
        };
        if dur > 0.0 {
            val.clamp(0.0, dur)
        } else {
            val.max(0.0)
        }
    }

    pub fn navigate_to(&mut self, route: NavRoute, cx: &mut Context<Self>) {
        if route == NavRoute::NewReleases && self.is_authorized && self.new_releases.is_empty() {
            let _ = self.cmd_tx.send(BackendCommand::FetchNewReleases);
        }
        if history_navigate(
            &mut self.active_route,
            &mut self.nav_stack,
            &mut self.forward_stack,
            route,
        ) {
            self.focused_input = FocusedInput::None;
            cx.notify();
        } else if self.focused_input != FocusedInput::None {
            self.focused_input = FocusedInput::None;
            cx.notify();
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if history_back(
            &mut self.active_route,
            &mut self.nav_stack,
            &mut self.forward_stack,
        ) {
            self.focused_input = FocusedInput::None;
            cx.notify();
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        if history_forward(
            &mut self.active_route,
            &mut self.nav_stack,
            &mut self.forward_stack,
        ) {
            self.focused_input = FocusedInput::None;
            cx.notify();
        }
    }

    pub fn open_album(
        &mut self,
        id: String,
        is_library: bool,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let key = DetailKey::Album {
            id: id.clone(),
            is_library,
            title,
        };
        let req_id = key.request_id();
        if !self.details_cache.contains_key(&req_id) {
            let _ = self
                .cmd_tx
                .send(BackendCommand::FetchAlbumDetail { id, is_library });
        }
        self.navigate_to(NavRoute::Detail(key), cx);
    }

    pub fn open_playlist(
        &mut self,
        id: String,
        is_library: bool,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let key = DetailKey::Playlist {
            id: id.clone(),
            is_library,
            title,
        };
        let req_id = key.request_id();
        if !self.details_cache.contains_key(&req_id) {
            let _ = self
                .cmd_tx
                .send(BackendCommand::FetchPlaylistDetail { id, is_library });
        }
        self.navigate_to(NavRoute::Detail(key), cx);
    }

    pub fn open_artist(
        &mut self,
        id: String,
        is_library: bool,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let key = DetailKey::Artist {
            id: id.clone(),
            is_library,
            title,
        };
        let req_id = key.request_id();
        if !self.details_cache.contains_key(&req_id) {
            let _ = self
                .cmd_tx
                .send(BackendCommand::FetchArtistDetail { id, is_library });
        }
        self.navigate_to(NavRoute::Detail(key), cx);
    }

    pub fn play_track_list(&self, tracks: &[Track], start_index: usize, shuffle: bool) {
        if tracks.is_empty() {
            return;
        }
        // Keep queue payload snappy for MusicKit when starting inside very large libraries.
        const MAX_QUEUE_WINDOW: usize = 250;
        let (window_start, window_end) = if tracks.len() > MAX_QUEUE_WINDOW && !shuffle {
            let start = start_index.saturating_sub(25);
            let end = (start + MAX_QUEUE_WINDOW).min(tracks.len());
            (start, end)
        } else if tracks.len() > MAX_QUEUE_WINDOW {
            (0, MAX_QUEUE_WINDOW)
        } else {
            (0, tracks.len())
        };

        let play_ids: Vec<String> = tracks[window_start..window_end]
            .iter()
            .map(|t| t.effective_play_id().to_string())
            .collect();
        let adj_index = start_index.saturating_sub(window_start).min(play_ids.len().saturating_sub(1));

        let _ = self.cmd_tx.send(BackendCommand::PlayTracks {
            play_ids,
            start_index: adj_index,
            shuffle,
        });
    }

    pub fn play_container(&self, kind: ContainerKind, id: String, shuffle: bool) {
        let _ = self
            .cmd_tx
            .send(BackendCommand::PlayContainer { kind, id, shuffle });
    }

    pub fn toggle_right_panel(&mut self, mode: RightPanelMode, cx: &mut Context<Self>) {
        if self.right_panel == Some(mode) {
            self.right_panel = None;
        } else {
            self.right_panel = Some(mode);
        }
        cx.notify();
    }

    pub fn set_volume(&mut self, vol: f64, cx: &mut Context<Self>) {
        let clamped = vol.clamp(0.0, 1.0);
        if clamped > 0.01 {
            self.saved_unmuted_volume = clamped;
        }
        self.playback.volume = clamped;
        self.last_sent_volume = clamped;
        let _ = self.cmd_tx.send(BackendCommand::SetVolume(clamped));
        cx.notify();
    }

    pub fn begin_volume_drag(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        self.active_drag = ActiveDrag::Volume;
        if let Some(vol) = slider_fraction(mouse_x, self.volume_bar_bounds.get()) {
            self.set_volume(vol, cx);
        }
    }

    pub fn begin_seek_drag(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        if self.playback.duration_secs <= 0.0 {
            return;
        }
        self.active_drag = ActiveDrag::Seek;
        if let Some(frac) = slider_fraction(mouse_x, self.seek_bar_bounds.get()) {
            self.seek_drag_secs = Some(frac * self.playback.duration_secs);
            cx.notify();
        }
    }

    pub fn handle_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_drag == ActiveDrag::None {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_drag(cx);
            return;
        }
        match self.active_drag {
            ActiveDrag::Volume => {
                if let Some(vol) = slider_fraction(ev.position.x, self.volume_bar_bounds.get()) {
                    self.playback.volume = vol;
                    if vol > 0.01 {
                        self.saved_unmuted_volume = vol;
                    }
                    if (vol - self.last_sent_volume).abs() >= 0.015 || vol == 0.0 || vol == 1.0 {
                        self.last_sent_volume = vol;
                        let _ = self.cmd_tx.send(BackendCommand::SetVolume(vol));
                    }
                    cx.notify();
                }
            }
            ActiveDrag::Seek => {
                if self.playback.duration_secs > 0.0
                    && let Some(frac) = slider_fraction(ev.position.x, self.seek_bar_bounds.get())
                {
                    self.seek_drag_secs = Some(frac * self.playback.duration_secs);
                    cx.notify();
                }
            }
            ActiveDrag::None => {}
        }
    }

    pub fn finish_drag(&mut self, cx: &mut Context<Self>) {
        match self.active_drag {
            ActiveDrag::Volume => {
                let vol = self.playback.volume.clamp(0.0, 1.0);
                if (vol - self.last_sent_volume).abs() > 0.001 {
                    self.last_sent_volume = vol;
                    let _ = self.cmd_tx.send(BackendCommand::SetVolume(vol));
                }
                self.active_drag = ActiveDrag::None;
                cx.notify();
            }
            ActiveDrag::Seek => {
                self.active_drag = ActiveDrag::None;
                if let Some(target) = self.seek_drag_secs.take() {
                    self.playback.current_time_secs = target;
                    self.last_time_sync = Instant::now();
                    let _ = self.cmd_tx.send(BackendCommand::Seek(target));
                }
                cx.notify();
            }
            ActiveDrag::None => {}
        }
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.playback.volume > 0.01 {
            self.saved_unmuted_volume = self.playback.volume;
            self.set_volume(0.0, cx);
        } else {
            let restore = if self.saved_unmuted_volume > 0.05 {
                self.saved_unmuted_volume
            } else {
                0.75
            };
            self.set_volume(restore, cx);
        }
    }

    pub fn recompute_library_filters(&mut self) {
        let q = self.library_filter.trim().to_lowercase();
        if q.is_empty() {
            self.filtered_song_indices = (0..self.library_songs.len()).collect();
            self.filtered_album_indices = (0..self.library_albums.len()).collect();
            self.filtered_artist_indices = (0..self.library_artists.len()).collect();
            return;
        }

        self.filtered_song_indices = self
            .library_songs
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.title.to_lowercase().contains(&q)
                    || s.artist.to_lowercase().contains(&q)
                    || s.album.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();

        self.filtered_album_indices = self
            .library_albums
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                a.name.to_lowercase().contains(&q) || a.artist.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();

        self.filtered_artist_indices = self
            .library_artists
            .iter()
            .enumerate()
            .filter(|(_, a)| a.name.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();
    }

    fn trigger_catalog_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search_loading = true;
        let _ = self.cmd_tx.send(BackendCommand::Search(q));
        self.navigate_to(NavRoute::Search, cx);
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        if key == "escape" {
            if self.focused_input != FocusedInput::None {
                self.focused_input = FocusedInput::None;
                cx.notify();
            } else if self.right_panel.is_some() {
                self.right_panel = None;
                cx.notify();
            } else if !self.nav_stack.is_empty() {
                self.go_back(cx);
            }
            return;
        }

        if mods.control && key == "f" {
            self.focused_input = FocusedInput::CatalogSearch;
            cx.notify();
            return;
        }

        if mods.alt && key == "left" {
            self.go_back(cx);
            return;
        }

        if mods.alt && key == "right" {
            self.go_forward(cx);
            return;
        }

        if self.focused_input != FocusedInput::None {
            if mods.control && key == "v" {
                if let Some(clip) = cx.read_from_clipboard()
                    && let Some(text) = clip.text()
                {
                    let clean: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
                    match self.focused_input {
                        FocusedInput::CatalogSearch => self.search_query.push_str(&clean),
                        FocusedInput::LibraryFilter => {
                            self.library_filter.push_str(&clean);
                            self.recompute_library_filters();
                        }
                        FocusedInput::None => {}
                    }
                    cx.notify();
                }
                return;
            }

            if key == "backspace" {
                match self.focused_input {
                    FocusedInput::CatalogSearch => {
                        self.search_query.pop();
                    }
                    FocusedInput::LibraryFilter => {
                        self.library_filter.pop();
                        self.recompute_library_filters();
                    }
                    FocusedInput::None => {}
                }
                cx.notify();
                return;
            }

            if key == "enter" {
                if self.focused_input == FocusedInput::CatalogSearch {
                    self.trigger_catalog_search(cx);
                } else {
                    self.focused_input = FocusedInput::None;
                    cx.notify();
                }
                return;
            }

            if !mods.control
                && !mods.alt
                && !mods.platform
                && let Some(ch) = &event.keystroke.key_char
                && !ch.chars().any(char::is_control)
            {
                match self.focused_input {
                    FocusedInput::CatalogSearch => self.search_query.push_str(ch),
                    FocusedInput::LibraryFilter => {
                        self.library_filter.push_str(ch);
                        self.recompute_library_filters();
                    }
                    FocusedInput::None => {}
                }
                cx.notify();
            }
            return;
        }

        // Global player & navigation shortcuts when no text field is active.
        if key == "/" {
            self.focused_input = FocusedInput::CatalogSearch;
            cx.notify();
        } else if key == "space" {
            let _ = self.cmd_tx.send(BackendCommand::TogglePlayPause);
        } else if mods.control && key == "right" {
            let _ = self.cmd_tx.send(BackendCommand::Next);
        } else if mods.control && key == "left" {
            let _ = self.cmd_tx.send(BackendCommand::Previous);
        } else if mods.shift && key == "right" {
            let target = (self.current_playback_secs() + 10.0)
                .min(self.playback.duration_secs.max(0.0));
            self.playback.current_time_secs = target;
            self.last_time_sync = Instant::now();
            let _ = self.cmd_tx.send(BackendCommand::Seek(target));
            cx.notify();
        } else if mods.shift && key == "left" {
            let target = (self.current_playback_secs() - 10.0).max(0.0);
            self.playback.current_time_secs = target;
            self.last_time_sync = Instant::now();
            let _ = self.cmd_tx.send(BackendCommand::Seek(target));
            cx.notify();
        } else if mods.control && key == "up" {
            self.set_volume(self.playback.volume + 0.05, cx);
        } else if mods.control && key == "down" {
            self.set_volume(self.playback.volume - 0.05, cx);
        } else if key == "m" && !mods.control {
            self.toggle_mute(cx);
        } else if key == "l" && !mods.control {
            self.toggle_right_panel(RightPanelMode::Lyrics, cx);
        } else if key == "q" && !mods.control {
            self.toggle_right_panel(RightPanelMode::Queue, cx);
        }
    }
}

impl Render for AppleMusicApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut middle = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .child(render_sidebar(self, cx))
            .child(render_main_area(self, cx));

        if let Some(mode) = self.right_panel {
            middle = middle.child(render_right_panel(self, mode, cx));
        }

        div()
            .size_full()
            .bg(c(BG_WINDOW))
            .text_color(c(TEXT_PRIMARY))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _ev, _window, cx| {
                    this.go_back(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _ev, _window, cx| {
                    this.go_forward(cx);
                }),
            )
            .flex()
            .flex_col()
            .child(middle)
            .child(render_player_bar(self, cx))
    }
}

pub fn slider_fraction(mouse_x: Pixels, bounds: Bounds<Pixels>) -> Option<f64> {
    let width = f32::from(bounds.size.width);
    if width <= 1.0 {
        return None;
    }
    let frac = ((f32::from(mouse_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
    Some(frac as f64)
}

const MAX_HISTORY_LEN: usize = 32;

fn push_capped(stack: &mut Vec<NavRoute>, route: NavRoute) {
    stack.push(route);
    if stack.len() > MAX_HISTORY_LEN {
        stack.remove(0);
    }
}

fn history_navigate(
    active: &mut NavRoute,
    back: &mut Vec<NavRoute>,
    forward: &mut Vec<NavRoute>,
    next: NavRoute,
) -> bool {
    if *active == next {
        return false;
    }
    let prev = std::mem::replace(active, next);
    push_capped(back, prev);
    forward.clear();
    true
}

fn history_back(
    active: &mut NavRoute,
    back: &mut Vec<NavRoute>,
    forward: &mut Vec<NavRoute>,
) -> bool {
    let Some(prev) = back.pop() else {
        return false;
    };
    let cur = std::mem::replace(active, prev);
    push_capped(forward, cur);
    true
}

fn history_forward(
    active: &mut NavRoute,
    back: &mut Vec<NavRoute>,
    forward: &mut Vec<NavRoute>,
) -> bool {
    let Some(next) = forward.pop() else {
        return false;
    };
    let cur = std::mem::replace(active, next);
    push_capped(back, cur);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_navigation_history_back_forward_and_clear() {
        let mut active = NavRoute::Home;
        let mut back = Vec::new();
        let mut forward = Vec::new();

        // Empty stacks are no-ops.
        assert!(!history_back(&mut active, &mut back, &mut forward));
        assert!(!history_forward(&mut active, &mut back, &mut forward));

        assert!(history_navigate(&mut active, &mut back, &mut forward, NavRoute::Charts));
        assert!(history_navigate(&mut active, &mut back, &mut forward, NavRoute::LibrarySongs));
        assert_eq!(active, NavRoute::LibrarySongs);
        assert_eq!(back, vec![NavRoute::Home, NavRoute::Charts]);
        assert!(forward.is_empty());

        // Same-route navigation is ignored.
        assert!(!history_navigate(&mut active, &mut back, &mut forward, NavRoute::LibrarySongs));

        // Back moves to Charts and records LibrarySongs on forward stack.
        assert!(history_back(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::Charts);
        assert_eq!(back, vec![NavRoute::Home]);
        assert_eq!(forward, vec![NavRoute::LibrarySongs]);

        // Forward restores LibrarySongs.
        assert!(history_forward(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::LibrarySongs);
        assert_eq!(back, vec![NavRoute::Home, NavRoute::Charts]);
        assert!(forward.is_empty());

        // Navigating to a new route after Back clears Forward history.
        assert!(history_back(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::Charts);
        assert!(!forward.is_empty());
        assert!(history_navigate(&mut active, &mut back, &mut forward, NavRoute::LibraryAlbums));
        assert!(forward.is_empty());
        assert_eq!(active, NavRoute::LibraryAlbums);
    }

    #[test]
    fn test_navigation_history_capped() {
        let mut active = NavRoute::Home;
        let mut back = Vec::new();
        let mut forward = Vec::new();

        for i in 0..45 {
            let next = NavRoute::Detail(DetailKey::Album {
                id: i.to_string(),
                is_library: false,
                title: format!("Album {i}"),
            });
            assert!(history_navigate(&mut active, &mut back, &mut forward, next));
        }
        assert_eq!(back.len(), MAX_HISTORY_LEN);
    }

    #[test]
    fn test_slider_fraction() {
        use gpui::{point, px, size};
        let empty = Bounds::new(point(px(10.), px(0.)), size(px(0.), px(10.)));
        assert!(slider_fraction(px(15.), empty).is_none());

        let bounds = Bounds::new(point(px(100.), px(0.)), size(px(200.), px(18.)));
        assert_eq!(slider_fraction(px(50.), bounds), Some(0.0));
        assert_eq!(slider_fraction(px(100.), bounds), Some(0.0));
        assert!((slider_fraction(px(200.), bounds).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(slider_fraction(px(300.), bounds), Some(1.0));
        assert_eq!(slider_fraction(px(450.), bounds), Some(1.0));
    }
}
