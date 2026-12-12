use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tracing::{debug, error, info, warn};

use crate::cache::{
    ArtworkCache, AuthSession, LibraryCache, SavedCookie, app_data_dir, clear_auth_session, keys,
    load_auth_session, save_auth_session,
};
use crate::cdp::{CdpClient, is_apple_music_app_url};
use crate::chromium::{ChromiumProcess, pick_free_port};
use crate::model::{
    Album, Artist, BackendCommand, BackendEvent, ChartsFeed, DetailContent, EngineStatus, HomeFeed,
    NewReleasesFeed, PlaybackSnapshot, Playlist, SearchResults, Track, TrackLyrics,
    artwork_cache_key, parse_ttml_lyrics,
};
use crate::mpris::MprisService;

const MUSICKIT_BRIDGE_JS: &str = include_str!("musickit_bridge.js");

const BLOCKED_HEADLESS_URLS: &[&str] = &[
    "*.jpg",
    "*.jpeg",
    "*.png",
    "*.webp",
    "*.gif",
    "*.woff",
    "*.woff2",
    "*.ttf",
    "*.otf",
    "*mzstatic.com/image/*",
];

pub struct BackendHandle {
    pub cmd_tx: UnboundedSender<BackendCommand>,
    pub event_rx: async_channel::Receiver<BackendEvent>,
}

pub fn start_backend() -> BackendHandle {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (event_tx, event_rx) = async_channel::unbounded();
    let cmd_tx_for_mpris = cmd_tx.clone();

    std::thread::Builder::new()
        .name("am-backend".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(4)
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    let _ = event_tx.try_send(BackendEvent::EngineStatus(EngineStatus::Error(
                        format!("Failed to create async runtime: {err}"),
                    )));
                    return;
                }
            };
            rt.block_on(run_backend_loop(cmd_rx, cmd_tx_for_mpris, event_tx));
        })
        .expect("spawn backend thread");

    BackendHandle { cmd_tx, event_rx }
}

struct HeadlessEngine {
    proc: ChromiumProcess,
    cdp: Arc<CdpClient>,
    bridge_rx: UnboundedReceiver<String>,
}

impl HeadlessEngine {
    async fn start(profile_dir: &Path, saved_auth: Option<&AuthSession>) -> Result<Self> {
        let port = pick_free_port()?;
        let mut proc = ChromiumProcess::spawn_headless(profile_dir, port)?;

        let init_res = Self::attach_and_init(port, saved_auth).await;
        match init_res {
            Ok((cdp, bridge_rx)) => Ok(Self {
                proc,
                cdp: Arc::new(cdp),
                bridge_rx,
            }),
            Err(err) => {
                proc.shutdown().await;
                Err(err)
            }
        }
    }

    async fn attach_and_init(
        port: u16,
        saved_auth: Option<&AuthSession>,
    ) -> Result<(CdpClient, UnboundedReceiver<String>)> {
        let ws_url = CdpClient::wait_for_page_ws_url(port, None, Duration::from_secs(15)).await?;
        let (cdp, bridge_rx) = CdpClient::connect(&ws_url).await?;

        cdp.call("Network.enable", json!({})).await?;
        cdp.call(
            "Network.setBlockedURLs",
            json!({ "urls": BLOCKED_HEADLESS_URLS }),
        )
        .await?;

        if let Some(auth) = saved_auth {
            let cookies_payload = build_cdp_cookie_payload(auth);
            if !cookies_payload.is_empty()
                && let Err(err) = cdp
                    .call("Network.setCookies", json!({ "cookies": cookies_payload }))
                    .await
            {
                debug!("Network.setCookies warning on boot: {err:#}");
            }
        }

        cdp.call("Page.enable", json!({})).await?;
        cdp.call("Runtime.enable", json!({})).await?;
        cdp.call("Runtime.addBinding", json!({ "name": "__gpuiBridge" }))
            .await?;
        cdp.call("Page.navigate", json!({ "url": "https://music.apple.com/" }))
            .await?;

        wait_for_musickit_and_inject_bridge(&cdp).await?;

        if let Some(auth) = saved_auth
            && !auth.music_user_token.is_empty()
        {
            if !wait_for_js_authorized(&cdp, Duration::from_secs(2)).await {
                let tok_s = serde_json::to_string(&auth.music_user_token).unwrap_or_else(|_| "\"\"".into());
                let sf_s = serde_json::to_string(&auth.storefront_id).unwrap_or_else(|_| "\"\"".into());
                let _ = cdp
                    .eval_void(&format!("window.__gpuiAm.applySavedAuth({tok_s}, {sf_s})"))
                    .await;
                let _ = wait_for_js_authorized(&cdp, Duration::from_secs(2)).await;
            }
        } else if let Ok(cookies) = fetch_cdp_cookies(&cdp).await
            && cookies
                .iter()
                .any(|c| c.name == "media-user-token" && !c.value.is_empty())
        {
            let _ = wait_for_js_authorized(&cdp, Duration::from_secs(2)).await;
        }

        // Self-heal storefront mismatch (e.g. account is on 'gb' while page loaded '/us/')
        // which otherwise forces MusicKit into 90-second previewOnly mode.
        if let Ok(sf_val) = cdp
            .eval_json(
                "(() => {
                    try {
                        const mk = window.MusicKit && window.MusicKit.getInstance ? window.MusicKit.getInstance() : null;
                        return {
                            is_authorized: Boolean(mk && mk.isAuthorized),
                            storefront_id: (mk && mk.storefrontId) ? String(mk.storefrontId) : '',
                            country_code: (mk && mk.storefrontCountryCode) ? String(mk.storefrontCountryCode) : '',
                            preview_only: Boolean(mk && mk.previewOnly)
                        };
                    } catch (_) {
                        return null;
                    }
                })()",
            )
            .await
            && let Some(obj) = sf_val.as_object()
        {
            let is_authed = obj.get("is_authorized").and_then(|v| v.as_bool()).unwrap_or(false);
            let sf_id = obj.get("storefront_id").and_then(|v| v.as_str()).unwrap_or("");
            let country = obj.get("country_code").and_then(|v| v.as_str()).unwrap_or("");
            let preview_only = obj.get("preview_only").and_then(|v| v.as_bool()).unwrap_or(false);

            if is_authed && !country.is_empty() && (sf_id != country || preview_only) {
                info!(
                    "aligning MusicKit storefront {} -> {} (preview_only={})",
                    sf_id, country, preview_only
                );
                let target_url = format!("https://music.apple.com/{country}/home");
                let _ = cdp.call("Page.navigate", json!({ "url": target_url })).await;
                wait_for_musickit_and_inject_bridge(&cdp).await?;
                let _ = wait_for_js_authorized(&cdp, Duration::from_secs(2)).await;

                if let Some(auth) = saved_auth
                    && auth.storefront_id != country
                {
                    let mut updated = auth.clone();
                    updated.storefront_id = country.to_string();
                    let _ = save_auth_session(&updated);
                }
            }
        }

        Ok((cdp, bridge_rx))
    }

    async fn shutdown(mut self) {
        self.cdp.browser_close().await;
        if let Ok(cdp) = Arc::try_unwrap(self.cdp) {
            cdp.close().await;
        }
        self.proc.wait_exit_or_shutdown().await;
    }
}

async fn wait_for_musickit_and_inject_bridge(cdp: &CdpClient) -> Result<()> {
    // Allow navigation to settle before polling the new page context.
    tokio::time::sleep(Duration::from_millis(250)).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let ready = cdp
            .eval_json(
                "(() => { try { return Boolean(window.MusicKit && window.MusicKit.getInstance()); } catch (_) { return false; } })()",
            )
            .await
            .unwrap_or(Value::Bool(false));
        if ready.as_bool() == Some(true) {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow!(
                "Timed out waiting for MusicKit.getInstance() in headless Chromium"
            ));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    cdp.eval_void(MUSICKIT_BRIDGE_JS)
        .await
        .context("inject musickit_bridge.js")?;
    Ok(())
}

fn persist_expiry_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        + 180.0 * 86_400.0
}

fn build_cdp_cookie_payload(auth: &AuthSession) -> Vec<Value> {
    let persist_exp = persist_expiry_secs();
    let mut payload = Vec::new();
    let mut has_mut = false;
    let mut has_itua = false;

    for c in &auth.cookies {
        if c.name == "media-user-token" && !c.value.is_empty() {
            has_mut = true;
        }
        if c.name == "itua" && !c.value.is_empty() {
            has_itua = true;
        }
        let exp = if c.expires > 0.0 {
            c.expires
        } else {
            persist_exp
        };
        payload.push(json!({
            "name": c.name,
            "value": c.value,
            "domain": c.domain,
            "path": c.path,
            "secure": c.secure,
            "httpOnly": c.http_only,
            "expires": exp,
        }));
    }

    if !has_mut && !auth.music_user_token.is_empty() {
        payload.push(json!({
            "name": "media-user-token",
            "value": auth.music_user_token,
            "domain": ".music.apple.com",
            "path": "/",
            "secure": true,
            "httpOnly": false,
            "expires": persist_exp,
        }));
    }
    if !has_itua && !auth.storefront_id.is_empty() && auth.storefront_id != "us" {
        payload.push(json!({
            "name": "itua",
            "value": auth.storefront_id,
            "domain": ".music.apple.com",
            "path": "/",
            "secure": true,
            "httpOnly": false,
            "expires": persist_exp,
        }));
    }

    payload
}

async fn wait_for_js_authorized(cdp: &CdpClient, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let authed = cdp
            .eval_json("(() => { try { return Boolean(window.MusicKit && window.MusicKit.getInstance() && window.MusicKit.getInstance().isAuthorized); } catch (_) { return false; } })()")
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if authed {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn fetch_cdp_cookies(cdp: &CdpClient) -> Result<Vec<SavedCookie>> {
    let res = cdp
        .call(
            "Network.getCookies",
            json!({
                "urls": [
                    "https://music.apple.com",
                    "https://apple.com",
                    "https://api.music.apple.com",
                    "https://amp-api.music.apple.com",
                    "https://play.itunes.apple.com"
                ]
            }),
        )
        .await?;

    let arr = res
        .get("cookies")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(value) = item.get("value").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(domain) = item.get("domain").and_then(|v| v.as_str()) else {
            continue;
        };
        let path = item
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("/")
            .to_string();
        let secure = item.get("secure").and_then(|v| v.as_bool()).unwrap_or(true);
        let http_only = item
            .get("httpOnly")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let expires = item
            .get("expires")
            .and_then(|v| v.as_f64())
            .unwrap_or(-1.0);
        out.push(SavedCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: domain.to_string(),
            path,
            secure,
            http_only,
            expires,
        });
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct BridgeAuthInfo {
    #[serde(default)]
    is_authorized: bool,
    #[serde(default = "default_storefront")]
    storefront_id: String,
    snapshot: Option<PlaybackSnapshot>,
}

fn default_storefront() -> String {
    "us".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BridgePushEvent {
    Snapshot {
        snapshot: PlaybackSnapshot,
    },
    Time {
        current_time_secs: f64,
        duration_secs: f64,
    },
    Auth {
        is_authorized: bool,
        storefront_id: String,
    },
    Error {
        message: String,
    },
}

struct BackendState {
    cache: Option<LibraryCache>,
    artwork: ArtworkCache,
    event_tx: async_channel::Sender<BackendEvent>,
    cmd_tx: UnboundedSender<BackendCommand>,
    mpris: Option<MprisService>,
    snapshot: PlaybackSnapshot,
    is_authorized: bool,
    storefront_id: String,
    lyrics_cache: HashMap<String, TrackLyrics>,
    last_lyrics_track_id: Option<String>,
}

impl BackendState {
    async fn handle_snapshot(&mut self, snap: PlaybackSnapshot) {
        let now_track_id = snap
            .now_playing
            .as_ref()
            .map(|t| t.effective_play_id().to_string());

        let mut mpris_art_path: Option<PathBuf> = None;

        if let Some(track) = &snap.now_playing
            && let Some(url) = &track.artwork_url
        {
            if let Some(existing) = self.artwork.lookup_existing(url, 300) {
                let key = artwork_cache_key(url, 300);
                let _ = self.event_tx.try_send(BackendEvent::ArtworkReady {
                    cache_key: key,
                    path: existing.clone(),
                });
                mpris_art_path = Some(existing);
            } else {
                self.artwork
                    .request_download(url.clone(), 300, self.event_tx.clone());
            }
            if self.artwork.lookup_existing(url, 128).is_none() {
                self.artwork
                    .request_download(url.clone(), 128, self.event_tx.clone());
            }
        }

        self.snapshot = snap.clone();
        if let Some(mpris) = &mut self.mpris {
            mpris.update(&snap, mpris_art_path.as_deref()).await;
        }
        let _ = self.event_tx.send(BackendEvent::PlaybackUpdated(snap.clone())).await;

        if now_track_id != self.last_lyrics_track_id {
            self.last_lyrics_track_id = now_track_id.clone();
            if let Some(track) = &snap.now_playing {
                let track_key = track.effective_play_id().to_string();
                if let Some(cached) = self.lyrics_cache.get(&track_key).cloned() {
                    let _ = self.event_tx.send(BackendEvent::LyricsLoaded(cached)).await;
                } else if self.is_authorized
                    && let Some(cat_id) = track.effective_catalog_id()
                {
                    let _ = self.cmd_tx.send(BackendCommand::FetchLyrics {
                        track_id: track_key,
                        catalog_id: cat_id.to_string(),
                    });
                } else {
                    let _ = self
                        .event_tx
                        .send(BackendEvent::LyricsLoaded(TrackLyrics {
                            track_id: track_key,
                            lines: Vec::new(),
                            is_synced: false,
                        }))
                        .await;
                }
            }
        }
    }

    async fn handle_time(&mut self, current_time_secs: f64, duration_secs: f64) {
        self.snapshot.current_time_secs = current_time_secs;
        if duration_secs > 0.0 {
            self.snapshot.duration_secs = duration_secs;
        }
        let art_path = self
            .snapshot
            .now_playing
            .as_ref()
            .and_then(|t| t.artwork_url.as_deref())
            .and_then(|url| self.artwork.lookup_existing(url, 300));
        if let Some(mpris) = &mut self.mpris {
            mpris.update(&self.snapshot, art_path.as_deref()).await;
        }
        let _ = self
            .event_tx
            .try_send(BackendEvent::PlaybackTimeUpdated {
                current_time_secs,
                duration_secs: self.snapshot.duration_secs,
            });
    }
}

async fn run_backend_loop(
    mut cmd_rx: UnboundedReceiver<BackendCommand>,
    cmd_tx: UnboundedSender<BackendCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
) {
    let cache = match LibraryCache::open() {
        Ok(c) => Some(c),
        Err(err) => {
            warn!("SQLite library cache unavailable: {err:#}");
            None
        }
    };
    let artwork = ArtworkCache::open_default().expect("create artwork cache dir");

    // 1. Emit cached SQLite data immediately so UI populates before Chromium boots.
    let mut saved_volume: Option<f64> = None;
    if let Some(c) = &cache {
        if let Ok(Some(songs)) = c.load_json::<Vec<Track>>(keys::LIBRARY_SONGS) {
            let _ = event_tx.send(BackendEvent::LibrarySongsLoaded(songs)).await;
        }
        if let Ok(Some(albums)) = c.load_json::<Vec<Album>>(keys::LIBRARY_ALBUMS) {
            let _ = event_tx.send(BackendEvent::LibraryAlbumsLoaded(albums)).await;
        }
        if let Ok(Some(artists)) = c.load_json::<Vec<Artist>>(keys::LIBRARY_ARTISTS) {
            let _ = event_tx.send(BackendEvent::LibraryArtistsLoaded(artists)).await;
        }
        if let Ok(Some(playlists)) = c.load_json::<Vec<Playlist>>(keys::LIBRARY_PLAYLISTS) {
            let _ = event_tx.send(BackendEvent::LibraryPlaylistsLoaded(playlists)).await;
        }
        if let Ok(Some(home)) = c.load_json::<HomeFeed>(keys::HOME_FEED) {
            let _ = event_tx.send(BackendEvent::HomeLoaded(home)).await;
        }
        if let Ok(Some(new_releases)) = c.load_json::<NewReleasesFeed>(keys::NEW_RELEASES_FEED) {
            let _ = event_tx.send(BackendEvent::NewReleasesLoaded(new_releases)).await;
        }
        if let Ok(Some(charts)) = c.load_json::<ChartsFeed>(keys::CHARTS_FEED) {
            let _ = event_tx.send(BackendEvent::ChartsLoaded(charts)).await;
        }
        if let Ok(Some(vol_str)) = c.get_meta(keys::META_VOLUME)
            && let Ok(v) = vol_str.parse::<f64>()
        {
            saved_volume = Some(v.clamp(0.0, 1.0));
        }
    }

    let mpris = match MprisService::start(cmd_tx.clone()).await {
        Ok(svc) => Some(svc),
        Err(err) => {
            warn!("MPRIS2 disabled: {err:#}");
            None
        }
    };

    let mut state = BackendState {
        cache,
        artwork,
        event_tx: event_tx.clone(),
        cmd_tx: cmd_tx.clone(),
        mpris,
        snapshot: PlaybackSnapshot::default(),
        is_authorized: false,
        storefront_id: "us".to_string(),
        lyrics_cache: HashMap::new(),
        last_lyrics_track_id: None,
    };

    let profile_dir = app_data_dir().join("chromium-profile");
    let mut engine = boot_headless(&profile_dir, &mut state, saved_volume).await;

    loop {
        if let Some(eng) = &mut engine {
            tokio::select! {
                maybe_bridge = eng.bridge_rx.recv() => {
                    match maybe_bridge {
                        Some(raw) => {
                            handle_bridge_message(&raw, &mut state).await;
                        }
                        None => {
                            warn!("headless Chromium CDP bridge closed unexpectedly");
                            let old = engine.take().unwrap();
                            old.shutdown().await;
                            let _ = state.event_tx.send(BackendEvent::EngineStatus(
                                EngineStatus::Error("Audio engine disconnected; restart or click Sign In to reconnect".to_string())
                            )).await;
                        }
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    match cmd {
                        BackendCommand::Shutdown => {
                            if let Some(old) = engine.take() {
                                old.shutdown().await;
                            }
                            break;
                        }
                        BackendCommand::StartSignIn => {
                            if let Some(old) = engine.take() {
                                old.shutdown().await;
                            }
                            let keep_running = run_signin_flow(&profile_dir, &mut state, &mut cmd_rx).await;
                            if !keep_running {
                                break;
                            }
                            engine = boot_headless(&profile_dir, &mut state, saved_volume).await;
                        }
                        BackendCommand::CancelSignIn => {}
                        other => {
                            let cdp = eng.cdp.clone();
                            dispatch_command(other, Some(cdp), &mut state).await;
                        }
                    }
                }
            }
        } else {
            let Some(cmd) = cmd_rx.recv().await else {
                break;
            };
            match cmd {
                BackendCommand::Shutdown => break,
                BackendCommand::StartSignIn => {
                    let keep_running = run_signin_flow(&profile_dir, &mut state, &mut cmd_rx).await;
                    if !keep_running {
                        break;
                    }
                    engine = boot_headless(&profile_dir, &mut state, saved_volume).await;
                }
                other => {
                    dispatch_command(other, None, &mut state).await;
                }
            }
        }
    }

    if let Some(old) = engine.take() {
        old.shutdown().await;
    }
    info!("backend loop shut down cleanly");
}

async fn boot_headless(
    profile_dir: &Path,
    state: &mut BackendState,
    saved_volume: Option<f64>,
) -> Option<HeadlessEngine> {
    let _ = state
        .event_tx
        .send(BackendEvent::EngineStatus(EngineStatus::Starting))
        .await;

    let saved_auth = load_auth_session().ok().flatten();

    match HeadlessEngine::start(profile_dir, saved_auth.as_ref()).await {
        Ok(eng) => {
            if let Some(vol) = saved_volume {
                let _ = eng
                    .cdp
                    .eval_void(&format!("window.__gpuiAm.setVolume({vol})"))
                    .await;
            }
            if let Ok(val) = eng.cdp.eval_json("window.__gpuiAm.ensureBound()").await
                && let Ok(info) = serde_json::from_value::<BridgeAuthInfo>(val)
            {
                state.is_authorized = info.is_authorized;
                state.storefront_id = info.storefront_id.clone();
                if let Some(c) = &state.cache {
                    let _ = c.set_meta(keys::META_STOREFRONT, &info.storefront_id);
                    let _ = c.set_meta(
                        keys::META_WAS_AUTHORIZED,
                        if info.is_authorized { "true" } else { "false" },
                    );
                }
                let _ = state
                    .event_tx
                    .send(BackendEvent::AuthChanged {
                        is_authorized: info.is_authorized,
                        storefront_id: info.storefront_id,
                    })
                    .await;
                if let Some(snap) = info.snapshot {
                    state.handle_snapshot(snap).await;
                }
            }

            let _ = state
                .event_tx
                .send(BackendEvent::EngineStatus(EngineStatus::Ready))
                .await;

            // Fetch live Charts and (if signed in) Home + New Releases + Library asynchronously.
            let _ = state.cmd_tx.send(BackendCommand::FetchCharts);
            if state.is_authorized {
                let _ = state.cmd_tx.send(BackendCommand::FetchHome);
                let _ = state.cmd_tx.send(BackendCommand::FetchNewReleases);
                let _ = state.cmd_tx.send(BackendCommand::RefreshLibrary);
            }

            Some(eng)
        }
        Err(err) => {
            error!("headless Chromium engine boot failed: {err:#}");
            let _ = state
                .event_tx
                .send(BackendEvent::EngineStatus(EngineStatus::Error(format!(
                    "{err:#}"
                ))))
                .await;
            None
        }
    }
}

#[derive(Debug, Deserialize)]
struct SignInPollState {
    #[serde(default)]
    is_authorized: bool,
    #[serde(default)]
    music_user_token: String,
    #[serde(default = "default_storefront")]
    storefront_id: String,
    #[serde(default)]
    has_doc_cookie: bool,
}

async fn poll_signin_state(cdp: &CdpClient) -> Result<(SignInPollState, Vec<SavedCookie>)> {
    let val = cdp
        .eval_json(
            "(() => {
                try {
                    const mk = window.MusicKit && window.MusicKit.getInstance ? window.MusicKit.getInstance() : null;
                    return {
                        is_authorized: Boolean(mk && mk.isAuthorized),
                        music_user_token: (mk && typeof mk.musicUserToken === 'string') ? mk.musicUserToken : '',
                        storefront_id: (mk && (mk.storefrontCountryCode || mk.storefrontId)) ? String(mk.storefrontCountryCode || mk.storefrontId) : 'us',
                        has_doc_cookie: document.cookie.includes('media-user-token=')
                    };
                } catch (_) {
                    return null;
                }
            })()",
        )
        .await?;

    let poll = if val.is_null() {
        SignInPollState {
            is_authorized: false,
            music_user_token: String::new(),
            storefront_id: "us".to_string(),
            has_doc_cookie: false,
        }
    } else {
        serde_json::from_value::<SignInPollState>(val)?
    };
    let cookies = fetch_cdp_cookies(cdp).await?;
    Ok((poll, cookies))
}

async fn run_signin_flow(
    profile_dir: &Path,
    state: &mut BackendState,
    cmd_rx: &mut UnboundedReceiver<BackendCommand>,
) -> bool {
    let _ = state
        .event_tx
        .send(BackendEvent::EngineStatus(EngineStatus::SigningIn))
        .await;
    let _ = state
        .event_tx
        .send(BackendEvent::Notification {
            message: "Sign in inside the Apple Music window — this app will connect automatically once signed in.".to_string(),
            is_error: false,
        })
        .await;

    let port = match pick_free_port() {
        Ok(p) => p,
        Err(err) => {
            let _ = state
                .event_tx
                .send(BackendEvent::Notification {
                    message: format!("Failed to allocate sign-in port: {err}"),
                    is_error: true,
                })
                .await;
            return true;
        }
    };

    let mut proc = match ChromiumProcess::spawn_signin_window(profile_dir, port) {
        Ok(p) => p,
        Err(err) => {
            let _ = state
                .event_tx
                .send(BackendEvent::Notification {
                    message: format!("Failed to launch Apple sign-in window: {err}"),
                    is_error: true,
                })
                .await;
            return true;
        }
    };

    let mut cdp_opt: Option<CdpClient> = None;
    let mut poll_tick = tokio::time::interval(Duration::from_millis(500));
    let mut keep_running = true;
    let mut signed_in = false;

    loop {
        tokio::select! {
            _ = poll_tick.tick() => {
                if proc.try_exited() {
                    info!("sign-in Chromium window closed by user");
                    break;
                }
                if cdp_opt.is_none()
                    && let Ok(ws_url) = CdpClient::wait_for_matching_page_ws_url(
                        port,
                        is_apple_music_app_url,
                        Duration::from_millis(300),
                    )
                    .await
                    && let Ok((cdp, _)) = CdpClient::connect(&ws_url).await
                {
                    let _ = cdp.call("Runtime.enable", json!({})).await;
                    let _ = cdp.call("Network.enable", json!({})).await;
                    cdp_opt = Some(cdp);
                }

                let Some(cdp) = cdp_opt.as_ref() else {
                    continue;
                };

                let (mut poll, mut cookies) = match poll_signin_state(cdp).await {
                    Ok(res) => res,
                    Err(err) => {
                        debug!("sign-in CDP connection lost (page likely navigated/reloaded), reconnecting: {err:#}");
                        if let Some(dead) = cdp_opt.take() {
                            dead.close().await;
                        }
                        continue;
                    }
                };

                let mut cookie_mut = cookies
                    .iter()
                    .find(|c| c.name == "media-user-token" && !c.value.is_empty())
                    .map(|c| c.value.clone())
                    .unwrap_or_default();
                let mut js_mut = poll.music_user_token.trim().to_string();

                if (poll.is_authorized && !js_mut.is_empty()) || !cookie_mut.is_empty() {
                    info!(
                        "Apple Music authorization detected in sign-in window (js_auth={}, has_cookie={}, has_doc_cookie={}, has_js_mut={})",
                        poll.is_authorized,
                        !cookie_mut.is_empty(),
                        poll.has_doc_cookie,
                        !js_mut.is_empty()
                    );

                    // Wait up to 3s for Apple's Reflector to finish persisting both JS auth and cookie state.
                    let settle_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
                    while (!poll.is_authorized || cookie_mut.is_empty())
                        && tokio::time::Instant::now() < settle_deadline
                    {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        if let Ok((p2, c2)) = poll_signin_state(cdp).await {
                            poll = p2;
                            cookies = c2;
                            if let Some(cm) = cookies
                                .iter()
                                .find(|c| c.name == "media-user-token" && !c.value.is_empty())
                            {
                                cookie_mut = cm.value.clone();
                            }
                            let jm = poll.music_user_token.trim();
                            if !jm.is_empty() {
                                js_mut = jm.to_string();
                            }
                        }
                    }

                    let final_token = if !js_mut.is_empty() {
                        js_mut
                    } else {
                        cookie_mut
                    };
                    let final_storefront = if poll.storefront_id.trim().is_empty() {
                        "us".to_string()
                    } else {
                        poll.storefront_id.trim().to_string()
                    };

                    if !final_token.is_empty() {
                        let persist_exp = persist_expiry_secs();
                        let _ = cdp
                            .call(
                                "Network.setCookie",
                                json!({
                                    "name": "media-user-token",
                                    "value": final_token,
                                    "domain": ".music.apple.com",
                                    "path": "/",
                                    "secure": true,
                                    "httpOnly": false,
                                    "expires": persist_exp,
                                }),
                            )
                            .await;
                        if let Ok(fresh_cookies) = fetch_cdp_cookies(cdp).await {
                            cookies = fresh_cookies;
                        }
                        let session = AuthSession {
                            music_user_token: final_token,
                            storefront_id: final_storefront,
                            cookies,
                        };
                        if let Err(err) = save_auth_session(&session) {
                            warn!("failed to persist AuthSession: {err:#}");
                        } else {
                            info!("saved Apple Music AuthSession to disk");
                        }
                    }

                    cdp.browser_close().await;
                    signed_in = true;
                    break;
                }
            }
            maybe_cmd = cmd_rx.recv() => {
                match maybe_cmd {
                    None | Some(BackendCommand::Shutdown) => {
                        keep_running = false;
                        break;
                    }
                    Some(BackendCommand::CancelSignIn) => {
                        info!("sign-in cancelled from UI");
                        break;
                    }
                    Some(BackendCommand::RaiseWindow) => {
                        let _ = state.event_tx.send(BackendEvent::RaiseWindowRequested).await;
                    }
                    Some(_) => {}
                }
            }
        }
    }

    if let Some(cdp) = cdp_opt.take() {
        if !signed_in {
            cdp.browser_close().await;
        }
        cdp.close().await;
    }
    proc.wait_exit_or_shutdown().await;

    if signed_in {
        let _ = state
            .event_tx
            .send(BackendEvent::Notification {
                message: "Signed in to Apple Music — syncing your library…".to_string(),
                is_error: false,
            })
            .await;
    }

    keep_running
}

async fn handle_bridge_message(raw: &str, state: &mut BackendState) {
    match serde_json::from_str::<BridgePushEvent>(raw) {
        Ok(BridgePushEvent::Snapshot { snapshot }) => {
            state.handle_snapshot(snapshot).await;
        }
        Ok(BridgePushEvent::Time {
            current_time_secs,
            duration_secs,
        }) => {
            state.handle_time(current_time_secs, duration_secs).await;
        }
        Ok(BridgePushEvent::Auth {
            is_authorized,
            storefront_id,
        }) => {
            let changed = state.is_authorized != is_authorized;
            state.is_authorized = is_authorized;
            state.storefront_id = storefront_id.clone();
            let _ = state
                .event_tx
                .send(BackendEvent::AuthChanged {
                    is_authorized,
                    storefront_id,
                })
                .await;
            if changed && is_authorized {
                let _ = state.cmd_tx.send(BackendCommand::FetchHome);
                let _ = state.cmd_tx.send(BackendCommand::FetchNewReleases);
                let _ = state.cmd_tx.send(BackendCommand::RefreshLibrary);
            }
        }
        Ok(BridgePushEvent::Error { message }) => {
            warn!("MusicKit playback error: {message}");
            let _ = state
                .event_tx
                .send(BackendEvent::Notification {
                    message,
                    is_error: true,
                })
                .await;
        }
        Err(err) => {
            debug!("ignored malformed bridge payload ({err}): {raw}");
        }
    }
}

async fn dispatch_command(
    cmd: BackendCommand,
    cdp_opt: Option<Arc<CdpClient>>,
    state: &mut BackendState,
) {
    match cmd {
        BackendCommand::RaiseWindow => {
            let _ = state
                .event_tx
                .send(BackendEvent::RaiseWindowRequested)
                .await;
        }
        BackendCommand::RequestArtwork { url, size } => {
            if let Some(path) = state.artwork.lookup_existing(&url, size) {
                let key = artwork_cache_key(&url, size);
                let _ = state
                    .event_tx
                    .try_send(BackendEvent::ArtworkReady {
                        cache_key: key,
                        path,
                    });
            } else {
                state
                    .artwork
                    .request_download(url, size, state.event_tx.clone());
            }
        }
        BackendCommand::TogglePlayPause
        | BackendCommand::Play
        | BackendCommand::Pause
        | BackendCommand::Stop
        | BackendCommand::Next
        | BackendCommand::Previous
        | BackendCommand::Seek(_)
        | BackendCommand::SetVolume(_)
        | BackendCommand::ToggleShuffle
        | BackendCommand::SetShuffle(_)
        | BackendCommand::CycleRepeat
        | BackendCommand::SetRepeat(_)
        | BackendCommand::PlayTracks { .. }
        | BackendCommand::PlayContainer { .. }
        | BackendCommand::PlayQueueIndex(_)
        | BackendCommand::PlayNext(_)
        | BackendCommand::PlayLater(_) => {
            let Some(cdp) = cdp_opt else {
                let _ = state
                    .event_tx
                    .send(BackendEvent::Notification {
                        message: "Audio engine is not ready yet".to_string(),
                        is_error: true,
                    })
                    .await;
                return;
            };
            if let BackendCommand::SetVolume(v) = &cmd
                && let Some(c) = &state.cache
            {
                let _ = c.set_meta(keys::META_VOLUME, &format!("{:.3}", v.clamp(0.0, 1.0)));
            }
            let expr = match cmd {
                BackendCommand::TogglePlayPause => "window.__gpuiAm.togglePlayPause()".to_string(),
                BackendCommand::Play => "window.__gpuiAm.play()".to_string(),
                BackendCommand::Pause => "window.__gpuiAm.pause()".to_string(),
                BackendCommand::Stop => "window.__gpuiAm.stop()".to_string(),
                BackendCommand::Next => "window.__gpuiAm.next()".to_string(),
                BackendCommand::Previous => "window.__gpuiAm.previous()".to_string(),
                BackendCommand::Seek(secs) => format!("window.__gpuiAm.seek({secs})"),
                BackendCommand::SetVolume(vol) => {
                    format!("window.__gpuiAm.setVolume({})", vol.clamp(0.0, 1.0))
                }
                BackendCommand::ToggleShuffle => "window.__gpuiAm.toggleShuffle()".to_string(),
                BackendCommand::SetShuffle(on) => format!("window.__gpuiAm.setShuffle({on})"),
                BackendCommand::CycleRepeat => "window.__gpuiAm.cycleRepeat()".to_string(),
                BackendCommand::SetRepeat(mode) => {
                    let s = serde_json::to_string(&mode).unwrap_or_else(|_| "\"none\"".into());
                    format!("window.__gpuiAm.setRepeat({s})")
                }
                BackendCommand::PlayTracks {
                    play_ids,
                    start_index,
                    shuffle,
                } => {
                    let ids_json = serde_json::to_string(&play_ids).unwrap_or_else(|_| "[]".into());
                    format!("window.__gpuiAm.playTracks({ids_json}, {start_index}, {shuffle})")
                }
                BackendCommand::PlayContainer { kind, id, shuffle } => {
                    let kind_s = serde_json::to_string(kind.as_musickit_key()).unwrap();
                    let id_s = serde_json::to_string(&id).unwrap();
                    format!("window.__gpuiAm.playContainer({kind_s}, {id_s}, {shuffle})")
                }
                BackendCommand::PlayQueueIndex(idx) => format!("window.__gpuiAm.playAt({idx})"),
                BackendCommand::PlayNext(id) => {
                    let id_s = serde_json::to_string(&id).unwrap();
                    format!("window.__gpuiAm.playNext({id_s})")
                }
                BackendCommand::PlayLater(id) => {
                    let id_s = serde_json::to_string(&id).unwrap();
                    format!("window.__gpuiAm.playLater({id_s})")
                }
                _ => unreachable!(),
            };

            match cdp.eval_json(&expr).await {
                Ok(val) if !val.is_null() => {
                    if let Ok(snap) = serde_json::from_value::<PlaybackSnapshot>(val) {
                        state.handle_snapshot(snap).await;
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    warn!("playback command failed: {err:#}");
                    let _ = state
                        .event_tx
                        .send(BackendEvent::Notification {
                            message: format!("Playback command failed: {err}"),
                            is_error: true,
                        })
                        .await;
                }
            }
        }
        BackendCommand::Search(term) => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            tokio::spawn(async move {
                let term_json = serde_json::to_string(&term).unwrap_or_else(|_| "\"\"".into());
                let expr = format!("window.__gpuiAm.search({term_json})");
                match cdp.eval_json(&expr).await {
                    Ok(val) => match serde_json::from_value::<SearchResults>(val) {
                        Ok(res) => {
                            let _ = event_tx.send(BackendEvent::SearchCompleted(res)).await;
                        }
                        Err(err) => warn!("decode SearchResults failed: {err}"),
                    },
                    Err(err) => {
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: format!("Search failed: {err}"),
                                is_error: true,
                            })
                            .await;
                    }
                }
            });
        }
        BackendCommand::FetchCharts => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cache = state.cache.clone();
            tokio::spawn(async move {
                match cdp.eval_json("window.__gpuiAm.fetchCharts()").await {
                    Ok(val) => match serde_json::from_value::<ChartsFeed>(val) {
                        Ok(feed) => {
                            if let Some(c) = &cache {
                                let _ = c.save_json(keys::CHARTS_FEED, &feed);
                            }
                            let _ = event_tx.send(BackendEvent::ChartsLoaded(feed)).await;
                        }
                        Err(err) => warn!("decode ChartsFeed failed: {err}"),
                    },
                    Err(err) => warn!("fetchCharts failed: {err:#}"),
                }
            });
        }
        BackendCommand::FetchHome => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cache = state.cache.clone();
            tokio::spawn(async move {
                match cdp.eval_json("window.__gpuiAm.fetchHome()").await {
                    Ok(val) => match serde_json::from_value::<HomeFeed>(val) {
                        Ok(feed) => {
                            if let Some(c) = &cache {
                                let _ = c.save_json(keys::HOME_FEED, &feed);
                            }
                            let _ = event_tx.send(BackendEvent::HomeLoaded(feed)).await;
                        }
                        Err(err) => warn!("decode HomeFeed failed: {err}"),
                    },
                    Err(err) => warn!("fetchHome failed: {err:#}"),
                }
            });
        }
        BackendCommand::FetchNewReleases => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cache = state.cache.clone();
            tokio::spawn(async move {
                match cdp.eval_json("window.__gpuiAm.fetchNewReleases()").await {
                    Ok(val) => match serde_json::from_value::<NewReleasesFeed>(val) {
                        Ok(feed) => {
                            if let Some(c) = &cache {
                                let _ = c.save_json(keys::NEW_RELEASES_FEED, &feed);
                            }
                            let _ = event_tx.send(BackendEvent::NewReleasesLoaded(feed)).await;
                        }
                        Err(err) => warn!("decode NewReleasesFeed failed: {err}"),
                    },
                    Err(err) => warn!("fetchNewReleases failed: {err:#}"),
                }
            });
        }
        BackendCommand::RefreshLibrary => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cache = state.cache.clone();
            tokio::spawn(async move {
                if let Ok(val) = cdp.eval_json("window.__gpuiAm.fetchLibraryPlaylists()").await
                    && let Ok(playlists) = serde_json::from_value::<Vec<Playlist>>(val)
                {
                    if let Some(c) = &cache {
                        let _ = c.save_json(keys::LIBRARY_PLAYLISTS, &playlists);
                    }
                    let _ = event_tx
                        .send(BackendEvent::LibraryPlaylistsLoaded(playlists))
                        .await;
                }
                if let Ok(val) = cdp.eval_json("window.__gpuiAm.fetchLibraryAlbums()").await
                    && let Ok(albums) = serde_json::from_value::<Vec<Album>>(val)
                {
                    if let Some(c) = &cache {
                        let _ = c.save_json(keys::LIBRARY_ALBUMS, &albums);
                    }
                    let _ = event_tx
                        .send(BackendEvent::LibraryAlbumsLoaded(albums))
                        .await;
                }
                if let Ok(val) = cdp.eval_json("window.__gpuiAm.fetchLibraryArtists()").await
                    && let Ok(artists) = serde_json::from_value::<Vec<Artist>>(val)
                {
                    if let Some(c) = &cache {
                        let _ = c.save_json(keys::LIBRARY_ARTISTS, &artists);
                    }
                    let _ = event_tx
                        .send(BackendEvent::LibraryArtistsLoaded(artists))
                        .await;
                }
                if let Ok(val) = cdp.eval_json("window.__gpuiAm.fetchLibrarySongs()").await
                    && let Ok(songs) = serde_json::from_value::<Vec<Track>>(val)
                {
                    if let Some(c) = &cache {
                        let _ = c.save_json(keys::LIBRARY_SONGS, &songs);
                    }
                    let _ = event_tx
                        .send(BackendEvent::LibrarySongsLoaded(songs))
                        .await;
                }
            });
        }
        BackendCommand::FetchAlbumDetail { id, is_library } => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            tokio::spawn(async move {
                let req_id = format!("album:{id}");
                let id_s = serde_json::to_string(&id).unwrap();
                let expr = format!("window.__gpuiAm.fetchAlbumDetail({id_s}, {is_library})");
                match cdp.eval_json(&expr).await {
                    Ok(val) => match serde_json::from_value::<DetailContent>(val) {
                        Ok(detail) => {
                            let _ = event_tx
                                .send(BackendEvent::DetailLoaded {
                                    request_id: req_id,
                                    detail,
                                })
                                .await;
                        }
                        Err(err) => warn!("decode album detail failed: {err}"),
                    },
                    Err(err) => {
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: format!("Failed to open album: {err}"),
                                is_error: true,
                            })
                            .await;
                    }
                }
            });
        }
        BackendCommand::FetchPlaylistDetail { id, is_library } => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            tokio::spawn(async move {
                let req_id = format!("playlist:{id}");
                let id_s = serde_json::to_string(&id).unwrap();
                let expr = format!("window.__gpuiAm.fetchPlaylistDetail({id_s}, {is_library})");
                match cdp.eval_json(&expr).await {
                    Ok(val) => match serde_json::from_value::<DetailContent>(val) {
                        Ok(detail) => {
                            let _ = event_tx
                                .send(BackendEvent::DetailLoaded {
                                    request_id: req_id,
                                    detail,
                                })
                                .await;
                        }
                        Err(err) => warn!("decode playlist detail failed: {err}"),
                    },
                    Err(err) => {
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: format!("Failed to open playlist: {err}"),
                                is_error: true,
                            })
                            .await;
                    }
                }
            });
        }
        BackendCommand::FetchArtistDetail { id, is_library } => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            tokio::spawn(async move {
                let req_id = format!("artist:{id}");
                let id_s = serde_json::to_string(&id).unwrap();
                let expr = format!("window.__gpuiAm.fetchArtistDetail({id_s}, {is_library})");
                match cdp.eval_json(&expr).await {
                    Ok(val) => match serde_json::from_value::<DetailContent>(val) {
                        Ok(detail) => {
                            let _ = event_tx
                                .send(BackendEvent::DetailLoaded {
                                    request_id: req_id,
                                    detail,
                                })
                                .await;
                        }
                        Err(err) => warn!("decode artist detail failed: {err}"),
                    },
                    Err(err) => {
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: format!("Failed to open artist: {err}"),
                                is_error: true,
                            })
                            .await;
                    }
                }
            });
        }
        BackendCommand::FetchLyrics {
            track_id,
            catalog_id,
        } => {
            if let Some(cached) = state.lyrics_cache.get(&track_id).cloned() {
                let _ = state.event_tx.send(BackendEvent::LyricsLoaded(cached)).await;
                return;
            }
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cat_s = serde_json::to_string(&catalog_id).unwrap();
            let expr = format!("window.__gpuiAm.fetchLyrics({cat_s})");
            match cdp.eval_json(&expr).await {
                Ok(val) => {
                    let lyrics = if let Some(ttml) = val.as_str() {
                        let lines = parse_ttml_lyrics(ttml);
                        TrackLyrics {
                            track_id: track_id.clone(),
                            is_synced: !lines.is_empty(),
                            lines,
                        }
                    } else {
                        TrackLyrics {
                            track_id: track_id.clone(),
                            lines: Vec::new(),
                            is_synced: false,
                        }
                    };
                    state.lyrics_cache.insert(track_id, lyrics.clone());
                    let _ = event_tx.send(BackendEvent::LyricsLoaded(lyrics)).await;
                }
                Err(err) => debug!("lyrics fetch skipped/failed: {err:#}"),
            }
        }
        BackendCommand::AddToLibrary { kind, id } => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cmd_tx = state.cmd_tx.clone();
            tokio::spawn(async move {
                let kind_s = serde_json::to_string(kind.as_api_key()).unwrap();
                let id_s = serde_json::to_string(&id).unwrap();
                let expr = format!("window.__gpuiAm.addToLibrary({kind_s}, {id_s})");
                match cdp.eval_json(&expr).await {
                    Ok(_) => {
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: "Added to your Apple Music Library".to_string(),
                                is_error: false,
                            })
                            .await;
                        let _ = cmd_tx.send(BackendCommand::RefreshLibrary);
                    }
                    Err(err) => {
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: format!("{err}"),
                                is_error: true,
                            })
                            .await;
                    }
                }
            });
        }
        BackendCommand::SignOut => {
            if let Some(cdp) = cdp_opt {
                let _ = cdp.eval_void("window.__gpuiAm.signOut()").await;
                let _ = cdp.call("Network.clearBrowserCookies", json!({})).await;
            }
            if let Err(err) = clear_auth_session() {
                warn!("failed to clear AuthSession file: {err:#}");
            }
            if let Some(c) = &state.cache {
                let _ = c.clear_user_library();
            }
            state.is_authorized = false;
            state.lyrics_cache.clear();
            let _ = state
                .event_tx
                .send(BackendEvent::AuthChanged {
                    is_authorized: false,
                    storefront_id: state.storefront_id.clone(),
                })
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibrarySongsLoaded(Vec::new()))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibraryAlbumsLoaded(Vec::new()))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibraryArtistsLoaded(Vec::new()))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibraryPlaylistsLoaded(Vec::new()))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::HomeLoaded(HomeFeed::default()))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::NewReleasesLoaded(NewReleasesFeed::default()))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::Notification {
                    message: "Signed out of Apple Music".to_string(),
                    is_error: false,
                })
                .await;
        }
        BackendCommand::StartSignIn | BackendCommand::CancelSignIn | BackendCommand::Shutdown => {}
    }
}

/// Live integration verification invoked via `--smoke-test`.
pub fn run_smoke_test_blocking() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()?;
    rt.block_on(run_smoke_test())
}

pub async fn run_smoke_test() -> Result<()> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_profile = std::env::temp_dir().join(format!("am_gpui_smoke_{stamp}"));

    println!("[smoke] booting headless Chromium profile at {}", tmp_profile.display());
    let eng = HeadlessEngine::start(&tmp_profile, None).await?;

    let result: Result<()> = async {
        let wv = eng.cdp.eval_json("window.__gpuiAm.checkWidevine()").await?;
        println!("[smoke] Widevine CDM check: {wv}");
        if wv.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Err(anyhow!("Widevine CDM check failed: {wv}"));
        }

        let snap_val = eng.cdp.eval_json("window.__gpuiAm.getSnapshot()").await?;
        println!(
            "[smoke] MusicKit storefront={} authorized={} preview_only={}",
            snap_val
                .get("storefront_id")
                .and_then(|v| v.as_str())
                .unwrap_or("?"),
            snap_val
                .get("is_authorized")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            snap_val
                .get("preview_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        );

        let charts_val = eng.cdp.eval_json("window.__gpuiAm.fetchCharts()").await?;
        let charts: ChartsFeed = serde_json::from_value(charts_val)?;
        println!(
            "[smoke] Charts fetched: {} songs, {} albums, {} playlists",
            charts.songs.len(),
            charts.albums.len(),
            charts.playlists.len()
        );
        if charts.songs.is_empty() {
            return Err(anyhow!("Charts returned 0 songs"));
        }

        let search_val = eng
            .cdp
            .eval_json("window.__gpuiAm.search(\"Daft Punk\")")
            .await?;
        let search: SearchResults = serde_json::from_value(search_val)?;
        println!(
            "[smoke] Search 'Daft Punk': {} songs, {} albums, {} artists",
            search.songs.len(),
            search.albums.len(),
            search.artists.len()
        );
        if let Some(first) = search.songs.first() {
            println!("[smoke] First match: '{}' — {}", first.title, first.artist);
        }

        let nr_val = eng
            .cdp
            .eval_json("window.__gpuiAm.fetchNewReleases()")
            .await?;
        let nr: NewReleasesFeed = serde_json::from_value(nr_val)?;
        println!(
            "[smoke] NewReleases schema OK: {} for_you, has_mix={}, {} extra_shelves",
            nr.for_you.len(),
            nr.new_music_mix.is_some(),
            nr.extra_shelves.len()
        );
        Ok(())
    }
    .await;

    println!("[smoke] shutting down headless Chromium...");
    eng.shutdown().await;
    let _ = std::fs::remove_dir_all(&tmp_profile);
    result
}
