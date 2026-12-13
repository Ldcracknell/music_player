use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use gpui::SharedString;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;
use tracing::{debug, error, info, warn};

use crate::cache::{
    ArtworkCache, AuthSession, LibraryCache, SavedCookie, StartupCacheData, app_data_dir,
    clear_auth_session, ensure_private_dir, jwt_has_remaining_ttl, keys, load_auth_session,
    save_auth_session,
};
use crate::cdp::{CdpClient, is_apple_music_app_url};
use crate::chromium::{ChromiumProcess, pick_free_port};
use crate::model::{
    Album, Artist, BackendCommand, BackendEvent, ChartsFeed, DetailContent, EngineStatus, HomeFeed,
    NewReleasesFeed, PlaybackSnapshot, PlaybackState, Playlist, RepeatMode, SearchResults,
    ShuffleMode, Track, TrackLyrics, artwork_cache_key_u64, effective_artwork_bucket,
    parse_ttml_lyrics,
};
use crate::mpris::MprisService;

const MUSICKIT_BRIDGE_JS: &str = include_str!("musickit_bridge.js");
const MAX_LYRICS_MEMORY_ENTRIES: usize = 64;
const MAX_EMPTY_LYRICS_ENTRIES: usize = 256;
const DEV_TOKEN_MIN_TTL_SECS: u64 = 3600;
const LIB_REFRESH_SKIP_AGE_SECS: u64 = 1200;

const MINIMAL_SHELL_HTML: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><script src=\"https://js-cdn.music.apple.com/musickit/v3/amp/musickit.js\"></script></head><body></body></html>";

const BLOCKED_HEADLESS_URLS: &[&str] = &[
    "*.jpg",
    "*.jpg?*",
    "*.jpeg",
    "*.jpeg?*",
    "*.png",
    "*.png?*",
    "*.webp",
    "*.webp?*",
    "*.gif",
    "*.gif?*",
    "*.svg",
    "*.svg?*",
    "*.ico",
    "*.ico?*",
    "*.avif",
    "*.avif?*",
    "*.woff",
    "*.woff?*",
    "*.woff2",
    "*.woff2?*",
    "*.ttf",
    "*.otf",
    "*mzstatic.com/image/*",
    "*mzstatic.com/video/*",
    "*mvod.itunes.apple.com/*",
    "*xp.apple.com/*",
    "*metrics.icloud.com/*",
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
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .max_blocking_threads(4)
                .thread_stack_size(512 * 1024)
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

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) & 63] as char);
        out.push(TABLE[(n >> 12) & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n & 63] as char
        } else {
            '='
        });
    }
    out
}

fn extract_index_asset_path(html: &str) -> Option<&str> {
    for prefix in ["\"/assets/index", "'/assets/index"] {
        let mut search_from = 0;
        while let Some(rel_idx) = html[search_from..].find(prefix) {
            let quote = prefix.as_bytes()[0] as char;
            let path_start = search_from + rel_idx + 1;
            if let Some(end_rel) = html[path_start..].find(quote) {
                let cand = &html[path_start..path_start + end_rel];
                if cand.ends_with(".js")
                    && cand.len() < 128
                    && !cand.bytes().any(|b| b.is_ascii_whitespace() || b == b'<' || b == b'>')
                {
                    return Some(cand);
                }
            }
            search_from = path_start;
        }
    }
    None
}

fn extract_dev_jwt(js_text: &str) -> Option<&str> {
    const JWT_PREFIX: &str = "eyJ";
    for (idx, _) in js_text.match_indices(JWT_PREFIX) {
        let tail = &js_text[idx..];
        let end = tail
            .bytes()
            .position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
            .unwrap_or(tail.len());
        let cand = &tail[..end];
        if cand.len() >= 80
            && cand.bytes().filter(|&b| b == b'.').count() == 2
            && jwt_has_remaining_ttl(cand, DEV_TOKEN_MIN_TTL_SECS)
        {
            return Some(cand);
        }
    }
    None
}

async fn try_fetch_dev_token(client: &reqwest::Client, storefront: &str) -> Result<String> {
    let sf = if storefront.is_empty() {
        "us"
    } else {
        storefront
    };
    let search_url = format!("https://music.apple.com/{sf}/search");
    let html = tokio::time::timeout(Duration::from_secs(6), async {
        client.get(&search_url).send().await?.error_for_status()?.text().await
    })
    .await
    .map_err(|_| anyhow!("timed out fetching music.apple.com/{sf}/search"))??;

    let asset_path = extract_index_asset_path(&html)
        .ok_or_else(|| anyhow!("failed to locate /assets/index*.js bundle"))?;
    let asset_url = format!("https://music.apple.com{asset_path}");
    let js_text = tokio::time::timeout(Duration::from_secs(8), async {
        client.get(&asset_url).send().await?.error_for_status()?.text().await
    })
    .await
    .map_err(|_| anyhow!("timed out fetching {asset_url}"))??;

    let token = extract_dev_jwt(&js_text)
        .ok_or_else(|| anyhow!("developer JWT not found in {asset_path}"))?;
    Ok(token.to_string())
}

#[derive(Deserialize)]
struct StorefrontStatus {
    #[serde(default)]
    is_authorized: bool,
    #[serde(default)]
    storefront_id: String,
    #[serde(default)]
    country_code: String,
    #[serde(default)]
    preview_only: bool,
}

struct HeadlessEngine {
    proc: ChromiumProcess,
    cdp: Arc<CdpClient>,
    bridge_rx: UnboundedReceiver<String>,
}

impl HeadlessEngine {
    async fn start(
        profile_dir: &Path,
        saved_auth: Option<&AuthSession>,
        preferred_storefront: Option<&str>,
        cached_dev_token: Option<&str>,
        http_client: Option<&reqwest::Client>,
        cache: Option<&LibraryCache>,
    ) -> Result<Self> {
        let port = pick_free_port()?;
        let mut proc = ChromiumProcess::spawn_headless(profile_dir, port).await?;

        let init_res = Self::attach_and_init(
            port,
            saved_auth,
            preferred_storefront,
            cached_dev_token,
            http_client,
            cache,
        )
        .await;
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

    async fn inject_saved_cookies(cdp: &CdpClient, auth: &AuthSession) {
        let cookies_payload = build_cdp_cookie_payload(auth);
        if cookies_payload.is_empty() {
            return;
        }
        if let Err(err) = cdp
            .call("Storage.setCookies", json!({ "cookies": cookies_payload }))
            .await
        {
            debug!("Storage.setCookies failed ({err:#}); falling back to Network.setCookies");
            let _ = cdp
                .call(
                    "Network.enable",
                    json!({ "maxTotalBufferSize": 0, "maxResourceBufferSize": 0, "maxPostDataSize": 0 }),
                )
                .await;
            if let Err(err2) = cdp
                .call("Network.setCookies", json!({ "cookies": cookies_payload }))
                .await
            {
                debug!("Network.setCookies warning on boot: {err2:#}");
            }
            let _ = cdp.call("Network.disable", json!({})).await;
        }
    }

    async fn try_boot_minimal_shell(
        cdp: &CdpClient,
        shell_b64: &str,
        sf: &str,
        dev_token: &str,
    ) -> Result<()> {
        cdp.set_shell_fulfill_html(Some(shell_b64.to_string()));
        cdp.call(
            "Fetch.enable",
            json!({
                "patterns": [{
                    "urlPattern": "https://music.apple.com/__gpui_shell/*",
                    "requestStage": "Request"
                }]
            }),
        )
        .await?;

        let res: Result<()> = async {
            let url = format!("https://music.apple.com/__gpui_shell/{sf}");
            cdp.call("Page.navigate", json!({ "url": url })).await?;

            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            let mut poll_ms = 40u64;
            loop {
                let loaded = cdp
                    .eval_as::<bool>(
                        "Boolean(window.MusicKit && typeof window.MusicKit.configure === 'function')",
                    )
                    .await
                    .unwrap_or(false);
                if loaded {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(anyhow!("timed out waiting for MusicKit.configure in shell"));
                }
                tokio::time::sleep(Duration::from_millis(poll_ms)).await;
                poll_ms = (poll_ms + 30).min(120);
            }

            let tok_json = serde_json::to_string(dev_token)?;
            let sf_json = serde_json::to_string(sf)?;
            let cfg_expr = format!(
                "(async () => {{ \
                    await window.MusicKit.configure({{ \
                        developerToken: {tok_json}, \
                        app: {{ name: 'Apple Music', build: '1.0' }}, \
                        storefrontId: {sf_json} \
                    }}); \
                    return Boolean(window.MusicKit.getInstance()); \
                }})()"
            );
            let ok = cdp.eval_as::<bool>(&cfg_expr).await?;
            if !ok {
                return Err(anyhow!("MusicKit.configure did not produce an instance"));
            }
            cdp.eval_void(MUSICKIT_BRIDGE_JS)
                .await
                .context("inject musickit_bridge.js")?;
            Ok(())
        }
        .await;

        let _ = cdp.call("Fetch.disable", json!({})).await;
        cdp.set_shell_fulfill_html(None);
        res
    }

    async fn attach_and_init(
        port: u16,
        saved_auth: Option<&AuthSession>,
        preferred_storefront: Option<&str>,
        cached_dev_token: Option<&str>,
        http_client: Option<&reqwest::Client>,
        cache: Option<&LibraryCache>,
    ) -> Result<(CdpClient, UnboundedReceiver<String>)> {
        let ws_url = CdpClient::wait_for_page_ws_url(port, None, Duration::from_secs(15)).await?;
        let (cdp, bridge_rx) = CdpClient::connect(&ws_url).await?;

        if let Some(auth) = saved_auth {
            Self::inject_saved_cookies(&cdp, auth).await;
        }

        cdp.call("Runtime.enable", json!({})).await?;
        cdp.call("Runtime.addBinding", json!({ "name": "__gpuiBridge" }))
            .await?;

        let sf = saved_auth
            .map(|a| a.storefront_id.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| preferred_storefront.filter(|s| !s.is_empty()))
            .unwrap_or("us");

        let mut resolved_dev_token: Option<String> = cached_dev_token
            .filter(|t| jwt_has_remaining_ttl(t, DEV_TOKEN_MIN_TTL_SECS))
            .map(ToOwned::to_owned);

        if resolved_dev_token.is_none()
            && let Some(client) = http_client
        {
            match try_fetch_dev_token(client, sf).await {
                Ok(tok) => {
                    if let Some(c) = cache {
                        c.set_meta_batch_async(vec![(keys::META_DEV_TOKEN, tok.clone())]);
                    }
                    resolved_dev_token = Some(tok);
                }
                Err(err) => {
                    debug!("dev token HTTP fetch failed ({err:#}); will fall back to full site");
                }
            }
        }

        let shell_b64 = encode_base64(MINIMAL_SHELL_HTML.as_bytes());
        let mut used_shell = false;
        if let Some(ref dev_token) = resolved_dev_token {
            match Self::try_boot_minimal_shell(&cdp, &shell_b64, sf, dev_token).await {
                Ok(()) => {
                    used_shell = true;
                    info!("booted MusicKit via minimal shell (sf={sf})");
                }
                Err(err) => {
                    warn!("minimal shell boot failed ({err:#}); falling back to full site");
                }
            }
        }

        if !used_shell {
            cdp.call(
                "Network.enable",
                json!({
                    "maxTotalBufferSize": 0,
                    "maxResourceBufferSize": 0,
                    "maxPostDataSize": 0,
                }),
            )
            .await?;
            cdp.call(
                "Network.setBlockedURLs",
                json!({ "urls": BLOCKED_HEADLESS_URLS }),
            )
            .await?;

            let initial_url = if sf != "us" {
                format!("https://music.apple.com/{sf}/search")
            } else {
                "https://music.apple.com/".to_string()
            };
            cdp.call("Page.navigate", json!({ "url": initial_url }))
                .await?;
            wait_for_musickit_and_inject_bridge(&cdp).await?;
            let _ = cdp.eval_void("window.__gpuiAm.pruneSpaDom()").await;
            let _ = cdp.call("Network.disable", json!({})).await;
        }

        if let Some(auth) = saved_auth
            && !auth.music_user_token.is_empty()
        {
            if !wait_for_js_authorized(&cdp, Duration::from_secs(2)).await {
                let tok_s = serde_json::to_string(&auth.music_user_token)
                    .unwrap_or_else(|_| "\"\"".into());
                let sf_s =
                    serde_json::to_string(&auth.storefront_id).unwrap_or_else(|_| "\"\"".into());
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
        if let Ok(Some(st)) = cdp
            .eval_as::<Option<StorefrontStatus>>(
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
            && st.is_authorized
            && !st.country_code.is_empty()
            && (st.storefront_id != st.country_code || st.preview_only)
        {
            let country = &st.country_code;
            info!(
                "aligning MusicKit storefront {} -> {} (preview_only={})",
                st.storefront_id, country, st.preview_only
            );

            let aligned = if used_shell && let Some(ref dev_token) = resolved_dev_token {
                Self::try_boot_minimal_shell(&cdp, &shell_b64, country, dev_token)
                    .await
                    .is_ok()
            } else {
                false
            };

            if !aligned {
                let target_url = format!("https://music.apple.com/{country}/search");
                let _ = cdp.call("Page.navigate", json!({ "url": target_url })).await;
                wait_for_musickit_and_inject_bridge(&cdp).await?;
                let _ = cdp.eval_void("window.__gpuiAm.pruneSpaDom()").await;
            }
            let _ = wait_for_js_authorized(&cdp, Duration::from_secs(2)).await;

            if let Some(auth) = saved_auth
                && auth.storefront_id != *country
            {
                let mut updated = auth.clone();
                updated.storefront_id = country.clone();
                tokio::task::spawn_blocking(move || {
                    let _ = save_auth_session(&updated);
                });
            }
        }

        Ok((cdp, bridge_rx))
    }

    async fn shutdown(mut self) {
        self.cdp.browser_close().await;
        self.proc.wait_exit_or_shutdown().await;
        if let Ok(cdp) = Arc::try_unwrap(self.cdp) {
            cdp.close().await;
        }
    }
}

async fn wait_for_musickit_and_inject_bridge(cdp: &CdpClient) -> Result<()> {
    tokio::time::sleep(Duration::from_millis(200)).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let ready = cdp
            .eval_as::<bool>(
                "Boolean(window.MusicKit && window.MusicKit.getInstance && window.MusicKit.getInstance())",
            )
            .await
            .unwrap_or(false);
        if ready {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow!(
                "Timed out waiting for MusicKit.getInstance() in headless Chromium"
            ));
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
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
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    build_cdp_cookie_payload_at(auth, now_secs)
}

fn build_cdp_cookie_payload_at(auth: &AuthSession, now_secs: f64) -> Vec<Value> {
    let persist_exp = now_secs + 180.0 * 86_400.0;
    let mut payload = Vec::new();
    let mut has_mut = false;
    let mut has_itua = false;

    for c in &auth.cookies {
        if c.expires > 0.0 && c.expires <= now_secs {
            continue;
        }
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
            .eval_as::<bool>(
                "Boolean(window.MusicKit && window.MusicKit.getInstance && window.MusicKit.getInstance()?.isAuthorized)",
            )
            .await
            .unwrap_or(false);
        if authed {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
}

#[derive(Deserialize)]
struct StorageCookiesResp {
    #[serde(default)]
    cookies: Vec<CdpCookieRaw>,
}

#[derive(Deserialize)]
struct CdpCookieRaw {
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    domain: String,
    #[serde(default = "default_cookie_path")]
    path: String,
    #[serde(default = "default_true")]
    secure: bool,
    #[serde(default, rename = "httpOnly")]
    http_only: bool,
    #[serde(default = "default_neg_one")]
    expires: f64,
}

fn default_cookie_path() -> String {
    "/".to_string()
}

fn default_true() -> bool {
    true
}

fn default_neg_one() -> f64 {
    -1.0
}

fn is_apple_cookie_domain(domain: &str) -> bool {
    let dom = domain.trim_start_matches('.');
    dom == "apple.com" || dom.ends_with(".apple.com")
}

async fn fetch_cdp_cookies(cdp: &CdpClient) -> Result<Vec<SavedCookie>> {
    let raw = cdp.call("Storage.getCookies", json!({})).await?;
    let parsed: StorageCookiesResp =
        serde_json::from_str(raw.get()).context("decode Storage.getCookies")?;
    let mut out = Vec::new();
    for c in parsed.cookies {
        if c.name.is_empty() || !is_apple_cookie_domain(&c.domain) {
            continue;
        }
        out.push(SavedCookie {
            name: c.name,
            value: c.value,
            domain: c.domain,
            path: c.path,
            secure: c.secure,
            http_only: c.http_only,
            expires: c.expires,
        });
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct BridgePlaybackSnapshot {
    pub state: PlaybackState,
    pub now_playing: Option<Track>,
    pub current_time_secs: f64,
    pub duration_secs: f64,
    pub volume: f64,
    pub shuffle: ShuffleMode,
    pub repeat: RepeatMode,
    pub queue: Arc<[Track]>,
    pub queue_position: usize,
    pub queue_changed: bool,
}

impl Default for BridgePlaybackSnapshot {
    fn default() -> Self {
        Self {
            state: PlaybackState::None,
            now_playing: None,
            current_time_secs: 0.0,
            duration_secs: 0.0,
            volume: 0.75,
            shuffle: ShuffleMode::Off,
            repeat: RepeatMode::None,
            queue: Arc::from([]),
            queue_position: 0,
            queue_changed: true,
        }
    }
}

impl BridgePlaybackSnapshot {
    fn into_snapshot(self, prev_queue: &Arc<[Track]>) -> PlaybackSnapshot {
        let queue = if self.queue_changed {
            self.queue
        } else {
            Arc::clone(prev_queue)
        };
        PlaybackSnapshot {
            state: self.state,
            now_playing: self.now_playing,
            current_time_secs: self.current_time_secs,
            duration_secs: self.duration_secs,
            volume: self.volume,
            shuffle: self.shuffle,
            repeat: self.repeat,
            queue,
            queue_position: self.queue_position,
        }
    }
}

#[derive(Debug, Deserialize)]
struct BridgeAuthInfo {
    #[serde(default)]
    is_authorized: bool,
    #[serde(default = "default_storefront")]
    storefront_id: String,
    #[serde(default)]
    preview_only: bool,
    snapshot: Option<BridgePlaybackSnapshot>,
}

fn default_storefront() -> String {
    "us".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BridgePushEvent {
    Snapshot {
        snapshot: Box<BridgePlaybackSnapshot>,
    },
    Time {
        current_time_secs: f64,
        duration_secs: f64,
        #[serde(default)]
        seeked: bool,
    },
    Volume {
        volume: f64,
    },
    Auth {
        is_authorized: bool,
        storefront_id: String,
        #[serde(default)]
        preview_only: bool,
    },
    Error {
        message: String,
    },
}

struct BackendState {
    cache: Option<LibraryCache>,
    artwork: Option<ArtworkCache>,
    event_tx: async_channel::Sender<BackendEvent>,
    cmd_tx: UnboundedSender<BackendCommand>,
    mpris_art_tx: UnboundedSender<(SharedString, Arc<Path>)>,
    lyrics_done_tx: UnboundedSender<TrackLyrics>,
    mpris: Option<MprisService>,
    snapshot: PlaybackSnapshot,
    is_authorized: bool,
    storefront_id: String,
    preview_only: bool,
    dev_token: Option<String>,
    saved_volume: f64,
    saved_shuffle: Option<bool>,
    saved_repeat: Option<RepeatMode>,
    pending_vol_save: Option<(f64, Instant)>,
    syncing_library: Arc<AtomicBool>,
    lyrics_cache: HashMap<SharedString, Arc<TrackLyrics>>,
    lyrics_order: VecDeque<SharedString>,
    empty_lyrics: HashSet<SharedString>,
    empty_lyrics_order: VecDeque<SharedString>,
    last_lyrics_track_id: Option<SharedString>,
}

impl BackendState {
    fn insert_lyrics_cache(&mut self, track_key: SharedString, lyrics: Arc<TrackLyrics>) {
        if !self.lyrics_cache.contains_key(&track_key) {
            while self.lyrics_cache.len() >= MAX_LYRICS_MEMORY_ENTRIES {
                if let Some(oldest) = self.lyrics_order.pop_front() {
                    self.lyrics_cache.remove(&oldest);
                } else {
                    break;
                }
            }
            self.lyrics_order.push_back(track_key.clone());
        }
        self.lyrics_cache.insert(track_key, lyrics);
    }

    fn record_empty_lyrics(&mut self, track_key: SharedString) {
        if self.empty_lyrics.insert(track_key.clone()) {
            self.empty_lyrics_order.push_back(track_key);
            while self.empty_lyrics_order.len() > MAX_EMPTY_LYRICS_ENTRIES {
                if let Some(oldest) = self.empty_lyrics_order.pop_front() {
                    self.empty_lyrics.remove(&oldest);
                }
            }
        }
    }

    async fn handle_snapshot(&mut self, raw_snap: BridgePlaybackSnapshot) {
        let snap = raw_snap.into_snapshot(&self.snapshot.queue);
        let now_track_id: Option<SharedString> = snap
            .now_playing
            .as_ref()
            .map(|t| SharedString::from(t.effective_play_id()));
        let track_changed = now_track_id != self.last_lyrics_track_id;

        let mut mpris_art_path: Option<Arc<Path>> = None;

        if track_changed
            && let Some(artwork) = &self.artwork
            && let Some(track) = &snap.now_playing
            && let Some(url) = &track.artwork_url
        {
            let play_id = SharedString::from(track.effective_play_id());
            if let Some(existing) = artwork.lookup_existing(url, 300) {
                let bucket = effective_artwork_bucket(url, 300);
                let hash = artwork_cache_key_u64(url, bucket);
                let _ = self.event_tx.try_send(BackendEvent::ArtworkReady {
                    hash,
                    size: bucket,
                    path: Arc::clone(&existing),
                });
                mpris_art_path = Some(existing);
            } else {
                artwork.request_download_with_hook(
                    url,
                    300,
                    self.event_tx.clone(),
                    Some((play_id, self.mpris_art_tx.clone())),
                );
            }
            if artwork.lookup_existing(url, 128).is_none() {
                artwork.request_download(url, 128, self.event_tx.clone());
            }
        }

        if snap.volume.is_finite() {
            self.saved_volume = snap.volume.clamp(0.0, 1.0);
        }
        let shuf_on = snap.shuffle.is_on();
        let rep_changed = self.saved_repeat != Some(snap.repeat);
        let shuf_changed = self.saved_shuffle != Some(shuf_on);
        if shuf_changed || rep_changed {
            let mut pairs = Vec::with_capacity(2);
            if shuf_changed {
                self.saved_shuffle = Some(shuf_on);
                pairs.push((
                    keys::META_SHUFFLE,
                    if shuf_on { "songs" } else { "off" }.to_string(),
                ));
            }
            if rep_changed {
                self.saved_repeat = Some(snap.repeat);
                let rep_str = match snap.repeat {
                    RepeatMode::One => "one",
                    RepeatMode::All => "all",
                    RepeatMode::None => "none",
                };
                pairs.push((keys::META_REPEAT, rep_str.to_string()));
            }
            if let Some(c) = &self.cache {
                c.set_meta_batch_async(pairs);
            }
        }

        if let Some(mpris) = &mut self.mpris {
            mpris.update(&snap, mpris_art_path.as_deref()).await;
        }
        let _ = self
            .event_tx
            .send(BackendEvent::PlaybackUpdated(snap.clone()))
            .await;

        if track_changed {
            self.last_lyrics_track_id = now_track_id;
            if let Some(track) = &snap.now_playing {
                let track_key = SharedString::from(track.effective_play_id());
                if let Some(cached) = self.lyrics_cache.get(&track_key).cloned() {
                    let _ = self.event_tx.send(BackendEvent::LyricsLoaded(cached)).await;
                } else if self.empty_lyrics.contains(&track_key) {
                    let _ = self
                        .event_tx
                        .send(BackendEvent::LyricsLoaded(Arc::new(TrackLyrics {
                            track_id: track_key,
                            lines: Vec::new(),
                            is_synced: false,
                        })))
                        .await;
                } else {
                    let db_cached = if let Some(c) = self.cache.clone() {
                        let key = track_key.clone();
                        tokio::task::spawn_blocking(move || c.load_lyrics(&key))
                            .await
                            .ok()
                            .flatten()
                    } else {
                        None
                    };
                    if let Some(db_lyrics) = db_cached {
                        let arc_lyrics = Arc::new(db_lyrics);
                        self.insert_lyrics_cache(track_key, Arc::clone(&arc_lyrics));
                        let _ = self
                            .event_tx
                            .send(BackendEvent::LyricsLoaded(arc_lyrics))
                            .await;
                    } else if self.is_authorized {
                        let catalog_id = track.effective_catalog_id().map(str::to_string);
                        let library_id = if track.is_library && !track.id.is_empty() {
                            Some(track.id.to_string())
                        } else {
                            None
                        };
                        if catalog_id.is_some() || library_id.is_some() {
                            let _ = self.cmd_tx.send(BackendCommand::FetchLyrics {
                                track_id: track_key.to_string(),
                                catalog_id,
                                library_id,
                            });
                        } else {
                            self.record_empty_lyrics(track_key.clone());
                            let _ = self
                                .event_tx
                                .send(BackendEvent::LyricsLoaded(Arc::new(TrackLyrics {
                                    track_id: track_key,
                                    lines: Vec::new(),
                                    is_synced: false,
                                })))
                                .await;
                        }
                    } else {
                        let _ = self
                            .event_tx
                            .send(BackendEvent::LyricsLoaded(Arc::new(TrackLyrics {
                                track_id: track_key,
                                lines: Vec::new(),
                                is_synced: false,
                            })))
                            .await;
                    }
                }
            }
        }

        self.snapshot = snap;
    }

    async fn handle_time(&mut self, current_time_secs: f64, duration_secs: f64, seeked: bool) {
        self.snapshot.current_time_secs = current_time_secs;
        if duration_secs > 0.0 {
            self.snapshot.duration_secs = duration_secs;
        }
        if let Some(mpris) = &mut self.mpris {
            mpris
                .update_time(current_time_secs, self.snapshot.duration_secs, seeked)
                .await;
        }
        let _ = self
            .event_tx
            .try_send(BackendEvent::PlaybackTimeUpdated {
                current_time_secs,
                duration_secs: self.snapshot.duration_secs,
            });
    }

    async fn handle_volume(&mut self, volume: f64) {
        if !volume.is_finite() {
            return;
        }
        let clamped = volume.clamp(0.0, 1.0);
        self.snapshot.volume = clamped;
        self.saved_volume = clamped;
        self.pending_vol_save = Some((clamped, Instant::now() + Duration::from_millis(400)));
        if let Some(mpris) = &mut self.mpris {
            mpris.update_volume(clamped).await;
        }
        let _ = self
            .event_tx
            .try_send(BackendEvent::PlaybackVolumeUpdated(clamped));
    }

    fn flush_pending_volume(&mut self) {
        if let Some((vol, _)) = self.pending_vol_save.take()
            && let Some(c) = &self.cache
        {
            let mut pairs = vec![(keys::META_VOLUME, format!("{vol:.3}"))];
            if vol > 0.01 {
                pairs.push((keys::META_UNMUTED_VOLUME, format!("{vol:.3}")));
            }
            c.set_meta_batch_async(pairs);
        }
    }
}

async fn wait_optional_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(dl) => tokio::time::sleep_until(dl).await,
        None => std::future::pending::<()>().await,
    }
}

async fn emit_startup_bundle(
    bundle: StartupCacheData,
    event_tx: &async_channel::Sender<BackendEvent>,
) -> Option<u64> {
    let songs_age = bundle.library_songs_age_secs;
    if let Some(songs) = bundle.library_songs {
        let _ = event_tx.send(BackendEvent::LibrarySongsLoaded(songs)).await;
    }
    if let Some(albums) = bundle.library_albums {
        let _ = event_tx
            .send(BackendEvent::LibraryAlbumsLoaded(albums))
            .await;
    }
    if let Some(artists) = bundle.library_artists {
        let _ = event_tx
            .send(BackendEvent::LibraryArtistsLoaded(artists))
            .await;
    }
    if let Some(playlists) = bundle.library_playlists {
        let _ = event_tx
            .send(BackendEvent::LibraryPlaylistsLoaded(playlists))
            .await;
    }
    if let Some(home) = bundle.home {
        let _ = event_tx.send(BackendEvent::HomeLoaded(home)).await;
    }
    if let Some(new_releases) = bundle.new_releases {
        let _ = event_tx
            .send(BackendEvent::NewReleasesLoaded(new_releases))
            .await;
    }
    if let Some(charts) = bundle.charts {
        let _ = event_tx.send(BackendEvent::ChartsLoaded(charts)).await;
    }
    songs_age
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
    let artwork = match ArtworkCache::open_default() {
        Ok(a) => Some(a),
        Err(err) => {
            warn!("default artwork cache dir failed ({err:#}); falling back to temp dir");
            ArtworkCache::new(std::env::temp_dir().join("apple-music-gpui/artwork"))
                .map_err(|e| warn!("fallback artwork cache failed: {e:#}"))
                .ok()
        }
    };
    if let Some(art) = &artwork {
        art.warm_index_async();
        let art_prune = art.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(25)).await;
            art_prune.prune_default_async();
        });
    }

    // Fast 1-query load of preferences + cached dev token + auth session so Chromium can launch immediately.
    let cache_for_prefs = cache.clone();
    let (prefs, dev_token, saved_auth) = tokio::task::spawn_blocking(move || {
        let (prefs, dev_token) = cache_for_prefs
            .as_ref()
            .map(|c| c.load_preferences_and_token())
            .unwrap_or_default();
        let auth = match load_auth_session() {
            Ok(a) => a,
            Err(err) => {
                warn!("failed to load saved AuthSession: {err:#}");
                None
            }
        };
        (prefs, dev_token, auth)
    })
    .await
    .unwrap_or_default();

    let _ = event_tx
        .send(BackendEvent::PreferencesLoaded(prefs.clone()))
        .await;

    let profile_dir = app_data_dir().join("chromium-profile");
    let pref_sf = saved_auth
        .as_ref()
        .map(|a| a.storefront_id.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| prefs.storefront_id.clone().filter(|s| !s.is_empty()));
    let http_client = artwork.as_ref().and_then(|a| a.http_client().ok()).cloned();

    // Concurrently: (1) load & emit SQLite blobs, (2) launch Chromium + minimal shell, (3) start MPRIS.
    let cache_for_bundle = cache.clone();
    let event_tx_bundle = event_tx.clone();
    let include_user_lib = prefs.was_authorized || saved_auth.is_some();
    let bundle_fut = async move {
        if let Some(c) = cache_for_bundle
            && let Ok(bundle) =
                tokio::task::spawn_blocking(move || c.load_startup_bundle(include_user_lib)).await
        {
            return emit_startup_bundle(bundle, &event_tx_bundle).await;
        }
        None
    };

    let saved_auth_boot = saved_auth;
    let dev_token_boot = dev_token.clone();
    let cache_boot = cache.clone();
    let engine_fut = HeadlessEngine::start(
        &profile_dir,
        saved_auth_boot.as_ref(),
        pref_sf.as_deref(),
        dev_token_boot.as_deref(),
        http_client.as_ref(),
        cache_boot.as_ref(),
    );
    let mpris_fut = MprisService::start(cmd_tx.clone());

    let _ = event_tx
        .send(BackendEvent::EngineStatus(EngineStatus::Starting))
        .await;

    let (library_songs_age, engine_res, mpris_res) =
        tokio::join!(bundle_fut, engine_fut, mpris_fut);

    let mpris = match mpris_res {
        Ok(svc) => Some(svc),
        Err(err) => {
            warn!("MPRIS2 disabled: {err:#}");
            None
        }
    };

    let (mpris_art_tx, mut mpris_art_rx) = mpsc::unbounded_channel::<(SharedString, Arc<Path>)>();
    let (lyrics_done_tx, mut lyrics_done_rx) = mpsc::unbounded_channel::<TrackLyrics>();

    let mut state = BackendState {
        cache,
        artwork,
        event_tx: event_tx.clone(),
        cmd_tx: cmd_tx.clone(),
        mpris_art_tx,
        lyrics_done_tx,
        mpris,
        snapshot: PlaybackSnapshot::default(),
        is_authorized: false,
        storefront_id: prefs.storefront_id.unwrap_or_else(|| "us".to_string()),
        preview_only: false,
        dev_token,
        saved_volume: prefs.volume.unwrap_or(0.75),
        saved_shuffle: prefs.shuffle,
        saved_repeat: prefs.repeat,
        pending_vol_save: None,
        syncing_library: Arc::new(AtomicBool::new(false)),
        lyrics_cache: HashMap::new(),
        lyrics_order: VecDeque::new(),
        empty_lyrics: HashSet::new(),
        empty_lyrics_order: VecDeque::new(),
        last_lyrics_track_id: None,
    };

    let skip_initial_lib_refresh =
        library_songs_age.is_some_and(|age| age < LIB_REFRESH_SKIP_AGE_SECS);
    let mut engine = finalize_booted_engine(engine_res, &mut state, skip_initial_lib_refresh).await;
    let mut engine_booted_at = engine.as_ref().map(|_| Instant::now());
    let mut reconnect_attempts: u32 = 0;
    let mut reconnect_at: Option<Instant> = None;
    let mut shutdown_ack: Option<async_channel::Sender<()>> = None;
    let mut queued_cmd: Option<BackendCommand> = None;

    loop {
        if let Some(cmd) = queued_cmd.take() {
            match cmd {
                BackendCommand::Shutdown(ack) => {
                    shutdown_ack = ack;
                    if let Some(old) = engine.take() {
                        old.shutdown().await;
                    }
                    break;
                }
                BackendCommand::RestartEngine => {
                    reconnect_attempts = 0;
                    reconnect_at = None;
                    if let Some(old) = engine.take() {
                        old.shutdown().await;
                    }
                    engine = boot_headless(&profile_dir, &mut state, false).await;
                    engine_booted_at = engine.as_ref().map(|_| Instant::now());
                }
                BackendCommand::StartSignIn => {
                    reconnect_at = None;
                    if let Some(old) = engine.take() {
                        old.shutdown().await;
                    }
                    let keep_running = run_signin_flow(&profile_dir, &mut state, &mut cmd_rx).await;
                    if !keep_running {
                        break;
                    }
                    engine = boot_headless(&profile_dir, &mut state, false).await;
                    engine_booted_at = engine.as_ref().map(|_| Instant::now());
                }
                BackendCommand::CancelSignIn => {}
                other => {
                    let cdp = engine.as_ref().map(|e| Arc::clone(&e.cdp));
                    dispatch_command(other, cdp, &mut state, &mut cmd_rx, &mut queued_cmd).await;
                }
            }
            continue;
        }

        let vol_deadline = state.pending_vol_save.map(|(_, dl)| dl);
        if let Some(eng) = &mut engine {
            tokio::select! {
                _ = wait_optional_deadline(vol_deadline) => {
                    state.flush_pending_volume();
                }
                Some((play_id, art_path)) = mpris_art_rx.recv() => {
                    if let Some(mpris) = &mut state.mpris {
                        mpris.update_artwork(&play_id, &art_path).await;
                    }
                }
                Some(lyrics) = lyrics_done_rx.recv() => {
                    if lyrics.lines.is_empty() {
                        state.record_empty_lyrics(lyrics.track_id.clone());
                        let _ = state.event_tx.send(BackendEvent::LyricsLoaded(Arc::new(lyrics))).await;
                    } else {
                        let arc_lyrics = Arc::new(lyrics);
                        if let Some(c) = &state.cache {
                            c.save_lyrics_async(arc_lyrics.track_id.clone(), Arc::clone(&arc_lyrics));
                        }
                        state.insert_lyrics_cache(arc_lyrics.track_id.clone(), Arc::clone(&arc_lyrics));
                        let _ = state.event_tx.send(BackendEvent::LyricsLoaded(arc_lyrics)).await;
                    }
                }
                maybe_bridge = eng.bridge_rx.recv() => {
                    match maybe_bridge {
                        Some(raw) => {
                            handle_bridge_message(&raw, &mut state).await;
                        }
                        None => {
                            warn!("headless Chromium CDP bridge closed unexpectedly");
                            let old = engine.take().unwrap();
                            old.shutdown().await;

                            if engine_booted_at.is_some_and(|t| t.elapsed() >= Duration::from_secs(60)) {
                                reconnect_attempts = 0;
                            }
                            reconnect_attempts += 1;
                            if reconnect_attempts <= 3 {
                                let delay_secs = match reconnect_attempts {
                                    1 => 1,
                                    2 => 2,
                                    _ => 5,
                                };
                                warn!("scheduling automatic engine reconnect in {delay_secs}s (attempt {reconnect_attempts}/3)");
                                let _ = state.event_tx.send(BackendEvent::EngineStatus(
                                    EngineStatus::Starting
                                )).await;
                                reconnect_at = Some(Instant::now() + Duration::from_secs(delay_secs));
                            } else {
                                let _ = state.event_tx.send(BackendEvent::EngineStatus(
                                    EngineStatus::Error("Audio engine disconnected after retries — click Reconnect Engine".to_string())
                                )).await;
                            }
                        }
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    queued_cmd = Some(cmd);
                }
            }
        } else {
            tokio::select! {
                _ = wait_optional_deadline(vol_deadline) => {
                    state.flush_pending_volume();
                }
                _ = wait_optional_deadline(reconnect_at) => {
                    reconnect_at = None;
                    engine = boot_headless(&profile_dir, &mut state, false).await;
                    if engine.is_some() {
                        engine_booted_at = Some(Instant::now());
                    } else {
                        let _ = state.event_tx.send(BackendEvent::EngineStatus(
                            EngineStatus::Error("Failed to reconnect audio engine — click Reconnect Engine".to_string())
                        )).await;
                    }
                }
                Some((play_id, art_path)) = mpris_art_rx.recv() => {
                    if let Some(mpris) = &mut state.mpris {
                        mpris.update_artwork(&play_id, &art_path).await;
                    }
                }
                Some(lyrics) = lyrics_done_rx.recv() => {
                    if lyrics.lines.is_empty() {
                        state.record_empty_lyrics(lyrics.track_id.clone());
                        let _ = state.event_tx.send(BackendEvent::LyricsLoaded(Arc::new(lyrics))).await;
                    } else {
                        let arc_lyrics = Arc::new(lyrics);
                        if let Some(c) = &state.cache {
                            c.save_lyrics_async(arc_lyrics.track_id.clone(), Arc::clone(&arc_lyrics));
                        }
                        state.insert_lyrics_cache(arc_lyrics.track_id.clone(), Arc::clone(&arc_lyrics));
                        let _ = state.event_tx.send(BackendEvent::LyricsLoaded(arc_lyrics)).await;
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    queued_cmd = Some(cmd);
                }
            }
        }
    }

    state.flush_pending_volume();
    if let Some(old) = engine.take() {
        old.shutdown().await;
    }
    if let Some(c) = state.cache.take() {
        let _ = tokio::task::spawn_blocking(move || c.flush_and_checkpoint()).await;
    }
    if let Some(ack) = shutdown_ack {
        let _ = ack.send(()).await;
    }
    info!("backend loop shut down cleanly");
}

async fn boot_headless(
    profile_dir: &Path,
    state: &mut BackendState,
    skip_refresh_if_fresh: bool,
) -> Option<HeadlessEngine> {
    let _ = state
        .event_tx
        .send(BackendEvent::EngineStatus(EngineStatus::Starting))
        .await;

    let saved_auth = tokio::task::spawn_blocking(load_auth_session)
        .await
        .ok()
        .and_then(|res| match res {
            Ok(a) => a,
            Err(err) => {
                warn!("failed to load saved AuthSession: {err:#}");
                None
            }
        });
    let pref_sf = saved_auth
        .as_ref()
        .map(|a| a.storefront_id.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            (!state.storefront_id.is_empty()).then_some(state.storefront_id.as_str())
        });
    let http_client = state.artwork.as_ref().and_then(|a| a.http_client().ok());

    let engine_res = HeadlessEngine::start(
        profile_dir,
        saved_auth.as_ref(),
        pref_sf,
        state.dev_token.as_deref(),
        http_client,
        state.cache.as_ref(),
    )
    .await;

    finalize_booted_engine(engine_res, state, skip_refresh_if_fresh).await
}

async fn finalize_booted_engine(
    engine_res: Result<HeadlessEngine>,
    state: &mut BackendState,
    skip_refresh: bool,
) -> Option<HeadlessEngine> {
    match engine_res {
        Ok(eng) => {
            let init_opts = json!({
                "volume": state.saved_volume,
                "shuffle": state.saved_shuffle,
                "repeat": state.saved_repeat,
            });
            let expr = format!("window.__gpuiAm.initSession({init_opts})");
            if let Ok(info) = eng.cdp.eval_as::<BridgeAuthInfo>(&expr).await {
                state.is_authorized = info.is_authorized;
                state.storefront_id = info.storefront_id.clone();
                state.preview_only = info.preview_only;
                if let Some(c) = &state.cache {
                    c.set_meta_batch_async(vec![
                        (keys::META_STOREFRONT, info.storefront_id.clone()),
                        (
                            keys::META_WAS_AUTHORIZED,
                            if info.is_authorized { "true" } else { "false" }.to_string(),
                        ),
                    ]);
                }
                let _ = state
                    .event_tx
                    .send(BackendEvent::AuthChanged {
                        is_authorized: info.is_authorized,
                        storefront_id: info.storefront_id,
                        preview_only: info.preview_only,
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

            let _ = state.cmd_tx.send(BackendCommand::FetchCharts);
            if state.is_authorized {
                let _ = state.cmd_tx.send(BackendCommand::FetchHome);
                let _ = state
                    .cmd_tx
                    .send(BackendCommand::FetchNewReleases { force: false });
                if !skip_refresh {
                    let _ = state.cmd_tx.send(BackendCommand::RefreshLibrary);
                } else {
                    debug!("skipping startup RefreshLibrary because cached songs are fresh");
                }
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
    let poll = cdp
        .eval_as::<Option<SignInPollState>>(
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
        .await?
        .unwrap_or_else(|| SignInPollState {
            is_authorized: false,
            music_user_token: String::new(),
            storefront_id: "us".to_string(),
            has_doc_cookie: false,
        });

    let cookies = if poll.is_authorized || poll.has_doc_cookie {
        fetch_cdp_cookies(cdp).await.unwrap_or_default()
    } else {
        Vec::new()
    };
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

    let mut proc = match ChromiumProcess::spawn_signin_window(profile_dir, port).await {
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

                if poll.is_authorized && (!js_mut.is_empty() || !cookie_mut.is_empty()) {
                    info!(
                        "Apple Music authorization detected in sign-in window (js_auth={}, has_cookie={}, has_doc_cookie={}, has_js_mut={})",
                        poll.is_authorized,
                        !cookie_mut.is_empty(),
                        poll.has_doc_cookie,
                        !js_mut.is_empty()
                    );

                    let settle_deadline = Instant::now() + Duration::from_secs(3);
                    while cookie_mut.is_empty() && Instant::now() < settle_deadline {
                        tokio::time::sleep(Duration::from_millis(250)).await;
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
                                "Storage.setCookies",
                                json!({
                                    "cookies": [{
                                        "name": "media-user-token",
                                        "value": final_token,
                                        "domain": ".music.apple.com",
                                        "path": "/",
                                        "secure": true,
                                        "httpOnly": false,
                                        "expires": persist_exp,
                                    }]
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
                        match tokio::task::spawn_blocking(move || save_auth_session(&session)).await {
                            Ok(Ok(())) => info!("saved Apple Music AuthSession to disk"),
                            Ok(Err(err)) => warn!("failed to persist AuthSession: {err:#}"),
                            Err(err) => warn!("save_auth_session join error: {err}"),
                        }
                    }

                    cdp.browser_close().await;
                    signed_in = true;
                    break;
                }
            }
            maybe_cmd = cmd_rx.recv() => {
                match maybe_cmd {
                    None | Some(BackendCommand::Shutdown(_)) => {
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
            state.handle_snapshot(*snapshot).await;
        }
        Ok(BridgePushEvent::Time {
            current_time_secs,
            duration_secs,
            seeked,
        }) => {
            state
                .handle_time(current_time_secs, duration_secs, seeked)
                .await;
        }
        Ok(BridgePushEvent::Volume { volume }) => {
            state.handle_volume(volume).await;
        }
        Ok(BridgePushEvent::Auth {
            is_authorized,
            storefront_id,
            preview_only,
        }) => {
            let changed = state.is_authorized != is_authorized;
            state.is_authorized = is_authorized;
            state.storefront_id = storefront_id.clone();
            state.preview_only = preview_only;
            let _ = state
                .event_tx
                .send(BackendEvent::AuthChanged {
                    is_authorized,
                    storefront_id,
                    preview_only,
                })
                .await;
            if changed && is_authorized {
                state.last_lyrics_track_id = None;
                let _ = state.cmd_tx.send(BackendCommand::FetchHome);
                let _ = state
                    .cmd_tx
                    .send(BackendCommand::FetchNewReleases { force: false });
                let _ = state.cmd_tx.send(BackendCommand::RefreshLibrary);
                if let Some(track) = &state.snapshot.now_playing {
                    let track_key = track.effective_play_id().to_string();
                    let catalog_id = track.effective_catalog_id().map(str::to_string);
                    let library_id = if track.is_library && !track.id.is_empty() {
                        Some(track.id.to_string())
                    } else {
                        None
                    };
                    if catalog_id.is_some() || library_id.is_some() {
                        let _ = state.cmd_tx.send(BackendCommand::FetchLyrics {
                            track_id: track_key,
                            catalog_id,
                            library_id,
                        });
                    }
                }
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
    cmd_rx: &mut UnboundedReceiver<BackendCommand>,
    queued_cmd: &mut Option<BackendCommand>,
) {
    match cmd {
        BackendCommand::RaiseWindow => {
            let _ = state
                .event_tx
                .send(BackendEvent::RaiseWindowRequested)
                .await;
        }
        BackendCommand::QuitApp => {
            let _ = state.event_tx.send(BackendEvent::QuitRequested).await;
        }
        BackendCommand::SaveUiPrefs {
            last_route,
            right_panel,
        } => {
            if let Some(c) = &state.cache {
                c.set_meta_batch_async(vec![
                    (keys::META_LAST_ROUTE, last_route),
                    (keys::META_RIGHT_PANEL, right_panel),
                ]);
            }
        }
        BackendCommand::RequestArtwork { url, size } => {
            let bucket = effective_artwork_bucket(&url, size);
            let hash = artwork_cache_key_u64(&url, bucket);
            let Some(artwork) = &state.artwork else {
                let _ = state
                    .event_tx
                    .try_send(BackendEvent::ArtworkFailed { hash, size: bucket });
                return;
            };
            if let Some(path) = artwork.lookup_existing(&url, size) {
                let _ = state.event_tx.try_send(BackendEvent::ArtworkReady {
                    hash,
                    size: bucket,
                    path,
                });
            } else {
                artwork.request_download(&url, size, state.event_tx.clone());
            }
        }
        BackendCommand::SetVolume(mut vol) => {
            // Coalesce burst volume drag messages without losing any following command.
            while let Ok(next) = cmd_rx.try_recv() {
                match next {
                    BackendCommand::SetVolume(v) => vol = v,
                    other => {
                        *queued_cmd = Some(other);
                        break;
                    }
                }
            }
            let Some(cdp) = cdp_opt else {
                return;
            };
            let clamped = vol.clamp(0.0, 1.0);
            state.handle_volume(clamped).await;
            let expr = format!("window.__gpuiAm.setVolume({clamped})");
            if let Err(err) = cdp.eval_void(&expr).await {
                warn!("setVolume failed: {err:#}");
            }
        }
        BackendCommand::TogglePlayPause
        | BackendCommand::Play
        | BackendCommand::Pause
        | BackendCommand::Stop
        | BackendCommand::Next
        | BackendCommand::Previous
        | BackendCommand::Seek(_)
        | BackendCommand::ToggleShuffle
        | BackendCommand::SetShuffle(_)
        | BackendCommand::CycleRepeat
        | BackendCommand::SetRepeat(_)
        | BackendCommand::PlayTracks { .. }
        | BackendCommand::PlayContainer { .. }
        | BackendCommand::PlayQueueIndex(_)
        | BackendCommand::PlayNext(_)
        | BackendCommand::PlayLater(_)
        | BackendCommand::RemoveFromQueue(_)
        | BackendCommand::ClearQueue => {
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
            if let BackendCommand::Seek(target) = &cmd
                && let Some(mpris) = &mut state.mpris
            {
                mpris
                    .update_time(*target, state.snapshot.duration_secs, true)
                    .await;
            }
            let expr = match cmd {
                BackendCommand::TogglePlayPause => "window.__gpuiAm.togglePlayPause()".to_string(),
                BackendCommand::Play => "window.__gpuiAm.play()".to_string(),
                BackendCommand::Pause => "window.__gpuiAm.pause()".to_string(),
                BackendCommand::Stop => "window.__gpuiAm.stop()".to_string(),
                BackendCommand::Next => "window.__gpuiAm.next()".to_string(),
                BackendCommand::Previous => "window.__gpuiAm.previous()".to_string(),
                BackendCommand::Seek(secs) => format!("window.__gpuiAm.seek({secs})"),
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
                    let shuf_js = match shuffle {
                        Some(true) => "true",
                        Some(false) => "false",
                        None => "null",
                    };
                    format!("window.__gpuiAm.playTracks({ids_json}, {start_index}, {shuf_js})")
                }
                BackendCommand::PlayContainer { kind, id, shuffle } => {
                    let kind_s = serde_json::to_string(kind.as_musickit_key()).unwrap();
                    let id_s = serde_json::to_string(&id).unwrap();
                    let shuf_js = match shuffle {
                        Some(true) => "true",
                        Some(false) => "false",
                        None => "null",
                    };
                    format!("window.__gpuiAm.playContainer({kind_s}, {id_s}, {shuf_js})")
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
                BackendCommand::RemoveFromQueue(idx) => {
                    format!("window.__gpuiAm.removeFromQueue({idx})")
                }
                BackendCommand::ClearQueue => "window.__gpuiAm.clearQueue()".to_string(),
                _ => unreachable!(),
            };

            if let Err(err) = cdp.eval_void(&expr).await {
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
        BackendCommand::Search(term) => {
            let Some(cdp) = cdp_opt else {
                let _ = state
                    .event_tx
                    .send(BackendEvent::SearchFailed(
                        "Audio engine is not ready yet".to_string(),
                    ))
                    .await;
                return;
            };
            let event_tx = state.event_tx.clone();
            tokio::spawn(async move {
                let term_json = serde_json::to_string(&term).unwrap_or_else(|_| "\"\"".into());
                let expr = format!("window.__gpuiAm.search({term_json})");
                match cdp.eval_as::<SearchResults>(&expr).await {
                    Ok(res) => {
                        let _ = event_tx
                            .send(BackendEvent::SearchCompleted(Arc::new(res)))
                            .await;
                    }
                    Err(err) => {
                        let msg = format!("Search failed: {err}");
                        let _ = event_tx.send(BackendEvent::SearchFailed(msg.clone())).await;
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: msg,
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
                match cdp.eval_as::<ChartsFeed>("window.__gpuiAm.fetchCharts()").await {
                    Ok(feed) => {
                        let arc = Arc::new(feed);
                        let _ = event_tx
                            .send(BackendEvent::ChartsLoaded(Arc::clone(&arc)))
                            .await;
                        if let Some(c) = cache {
                            c.save_json_async(keys::CHARTS_FEED, arc);
                        }
                    }
                    Err(err) => warn!("fetchCharts failed: {err:#}"),
                }
            });
        }
        BackendCommand::FetchHome => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cache = state.cache.clone();
            tokio::spawn(async move {
                match cdp.eval_as::<HomeFeed>("window.__gpuiAm.fetchHome()").await {
                    Ok(feed) => {
                        let arc = Arc::new(feed);
                        let _ = event_tx
                            .send(BackendEvent::HomeLoaded(Arc::clone(&arc)))
                            .await;
                        if let Some(c) = cache {
                            c.save_json_async(keys::HOME_FEED, arc);
                        }
                    }
                    Err(err) => warn!("fetchHome failed: {err:#}"),
                }
            });
        }
        BackendCommand::FetchNewReleases { force } => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cache = state.cache.clone();
            tokio::spawn(async move {
                let expr = format!("window.__gpuiAm.fetchNewReleases({force})");
                match cdp.eval_as::<NewReleasesFeed>(&expr).await {
                    Ok(feed) => {
                        let arc = Arc::new(feed);
                        let _ = event_tx
                            .send(BackendEvent::NewReleasesLoaded(Arc::clone(&arc)))
                            .await;
                        if let Some(c) = cache {
                            c.save_json_async(keys::NEW_RELEASES_FEED, arc);
                        }
                    }
                    Err(err) => warn!("fetchNewReleases failed: {err:#}"),
                }
            });
        }
        BackendCommand::RefreshLibrary => {
            let Some(cdp) = cdp_opt else { return };
            if state.syncing_library.swap(true, Ordering::SeqCst) {
                debug!("skipping overlapping RefreshLibrary");
                return;
            }
            let sync_flag = state.syncing_library.clone();
            let event_tx = state.event_tx.clone();
            let cache = state.cache.clone();
            tokio::spawn(async move {
                // Stagger sequential fetches to avoid spiking V8's 128 MiB heap limit.
                match cdp
                    .eval_as::<Arc<[Playlist]>>("window.__gpuiAm.fetchLibraryPlaylists()")
                    .await
                {
                    Ok(playlists) => {
                        let _ = event_tx
                            .send(BackendEvent::LibraryPlaylistsLoaded(Arc::clone(&playlists)))
                            .await;
                        if let Some(c) = &cache {
                            c.save_json_async(keys::LIBRARY_PLAYLISTS, playlists);
                        }
                    }
                    Err(err) => warn!("fetchLibraryPlaylists failed: {err:#}"),
                }

                tokio::time::sleep(Duration::from_millis(50)).await;
                match cdp
                    .eval_as_with_timeout::<Arc<[Track]>>(
                        "window.__gpuiAm.fetchLibrarySongs()",
                        Duration::from_secs(90),
                    )
                    .await
                {
                    Ok(songs) => {
                        let _ = event_tx
                            .send(BackendEvent::LibrarySongsLoaded(Arc::clone(&songs)))
                            .await;
                        if let Some(c) = &cache {
                            c.save_json_async(keys::LIBRARY_SONGS, songs);
                        }
                    }
                    Err(err) => warn!("fetchLibrarySongs failed: {err:#}"),
                }

                tokio::time::sleep(Duration::from_millis(50)).await;
                match cdp
                    .eval_as::<Arc<[Album]>>("window.__gpuiAm.fetchLibraryAlbums()")
                    .await
                {
                    Ok(albums) => {
                        let _ = event_tx
                            .send(BackendEvent::LibraryAlbumsLoaded(Arc::clone(&albums)))
                            .await;
                        if let Some(c) = &cache {
                            c.save_json_async(keys::LIBRARY_ALBUMS, albums);
                        }
                    }
                    Err(err) => warn!("fetchLibraryAlbums failed: {err:#}"),
                }

                tokio::time::sleep(Duration::from_millis(50)).await;
                match cdp
                    .eval_as::<Arc<[Artist]>>("window.__gpuiAm.fetchLibraryArtists()")
                    .await
                {
                    Ok(artists) => {
                        let _ = event_tx
                            .send(BackendEvent::LibraryArtistsLoaded(Arc::clone(&artists)))
                            .await;
                        if let Some(c) = &cache {
                            c.save_json_async(keys::LIBRARY_ARTISTS, artists);
                        }
                    }
                    Err(err) => warn!("fetchLibraryArtists failed: {err:#}"),
                }

                sync_flag.store(false, Ordering::SeqCst);
            });
        }
        BackendCommand::FetchAlbumDetail { id, is_library } => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            tokio::spawn(async move {
                let req_id = format!("album:{id}");
                let id_s = serde_json::to_string(&id).unwrap();
                let expr = format!("window.__gpuiAm.fetchAlbumDetail({id_s}, {is_library})");
                match cdp.eval_as::<DetailContent>(&expr).await {
                    Ok(detail) => {
                        let _ = event_tx
                            .send(BackendEvent::DetailLoaded {
                                request_id: req_id,
                                detail: Arc::new(detail),
                            })
                            .await;
                    }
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
                match cdp.eval_as::<DetailContent>(&expr).await {
                    Ok(detail) => {
                        let _ = event_tx
                            .send(BackendEvent::DetailLoaded {
                                request_id: req_id,
                                detail: Arc::new(detail),
                            })
                            .await;
                    }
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
                match cdp.eval_as::<DetailContent>(&expr).await {
                    Ok(detail) => {
                        let _ = event_tx
                            .send(BackendEvent::DetailLoaded {
                                request_id: req_id,
                                detail: Arc::new(detail),
                            })
                            .await;
                    }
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
            library_id,
        } => {
            let key = SharedString::from(track_id);
            if let Some(cached) = state.lyrics_cache.get(&key).cloned() {
                let _ = state.event_tx.send(BackendEvent::LyricsLoaded(cached)).await;
                return;
            }
            if state.empty_lyrics.contains(&key) {
                let _ = state
                    .event_tx
                    .send(BackendEvent::LyricsLoaded(Arc::new(TrackLyrics {
                        track_id: key,
                        lines: Vec::new(),
                        is_synced: false,
                    })))
                    .await;
                return;
            }
            if let Some(c) = state.cache.clone() {
                let k2 = key.clone();
                if let Ok(Some(db_cached)) =
                    tokio::task::spawn_blocking(move || c.load_lyrics(&k2)).await
                {
                    let arc_lyrics = Arc::new(db_cached);
                    state.insert_lyrics_cache(key, Arc::clone(&arc_lyrics));
                    let _ = state
                        .event_tx
                        .send(BackendEvent::LyricsLoaded(arc_lyrics))
                        .await;
                    return;
                }
            }
            let Some(cdp) = cdp_opt else {
                let _ = state
                    .event_tx
                    .send(BackendEvent::LyricsLoaded(Arc::new(TrackLyrics {
                        track_id: key,
                        lines: Vec::new(),
                        is_synced: false,
                    })))
                    .await;
                return;
            };
            let lyrics_done_tx = state.lyrics_done_tx.clone();
            let event_tx = state.event_tx.clone();
            tokio::spawn(async move {
                let cat_s = serde_json::to_string(&catalog_id).unwrap_or_else(|_| "null".into());
                let lib_s = serde_json::to_string(&library_id).unwrap_or_else(|_| "null".into());
                let expr = format!("window.__gpuiAm.fetchLyrics({cat_s}, {lib_s})");
                match cdp.eval_as::<Option<String>>(&expr).await {
                    Ok(opt_ttml) => {
                        let lyrics = if let Some(ttml) = opt_ttml {
                            let (lines, is_synced) = parse_ttml_lyrics(&ttml);
                            TrackLyrics {
                                track_id: key,
                                lines,
                                is_synced,
                            }
                        } else {
                            TrackLyrics {
                                track_id: key,
                                lines: Vec::new(),
                                is_synced: false,
                            }
                        };
                        let _ = lyrics_done_tx.send(lyrics);
                    }
                    Err(err) => {
                        debug!("lyrics fetch skipped/failed: {err:#}");
                        let _ = event_tx
                            .send(BackendEvent::LyricsLoaded(Arc::new(TrackLyrics {
                                track_id: key,
                                lines: Vec::new(),
                                is_synced: false,
                            })))
                            .await;
                    }
                }
            });
        }
        BackendCommand::AddToLibrary { kind, id } => {
            let Some(cdp) = cdp_opt else { return };
            let event_tx = state.event_tx.clone();
            let cmd_tx = state.cmd_tx.clone();
            tokio::spawn(async move {
                let kind_s = serde_json::to_string(kind.as_api_key()).unwrap();
                let id_s = serde_json::to_string(&id).unwrap();
                let expr = format!("window.__gpuiAm.addToLibrary({kind_s}, {id_s})");
                match cdp.eval_void(&expr).await {
                    Ok(()) => {
                        let _ = event_tx
                            .send(BackendEvent::Notification {
                                message: "Added to your Apple Music Library".to_string(),
                                is_error: false,
                            })
                            .await;
                        tokio::time::sleep(Duration::from_millis(1500)).await;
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
                let _ = cdp.eval_void("window.__gpuiAm.stop()").await;
                let _ = cdp.eval_void("window.__gpuiAm.signOut()").await;
                if cdp.call("Storage.clearCookies", json!({})).await.is_err() {
                    let _ = cdp.call("Network.clearBrowserCookies", json!({})).await;
                }
            }
            let cache_clone = state.cache.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(err) = clear_auth_session() {
                    warn!("failed to clear AuthSession file: {err:#}");
                }
                if let Some(c) = cache_clone
                    && let Err(err) = c.clear_user_library()
                {
                    warn!("failed to clear cached user library: {err:#}");
                }
            })
            .await;

            state.is_authorized = false;
            state.preview_only = false;
            state.lyrics_cache.clear();
            state.lyrics_order.clear();
            state.empty_lyrics.clear();
            state.empty_lyrics_order.clear();
            state.last_lyrics_track_id = None;
            let _ = state
                .event_tx
                .send(BackendEvent::AuthChanged {
                    is_authorized: false,
                    storefront_id: state.storefront_id.clone(),
                    preview_only: false,
                })
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibrarySongsLoaded(Arc::from([])))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibraryAlbumsLoaded(Arc::from([])))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibraryArtistsLoaded(Arc::from([])))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::LibraryPlaylistsLoaded(Arc::from([])))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::HomeLoaded(Arc::new(HomeFeed::default())))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::NewReleasesLoaded(Arc::new(
                    NewReleasesFeed::default(),
                )))
                .await;
            let _ = state
                .event_tx
                .send(BackendEvent::Notification {
                    message: "Signed out of Apple Music".to_string(),
                    is_error: false,
                })
                .await;
        }
        BackendCommand::RestartEngine
        | BackendCommand::StartSignIn
        | BackendCommand::CancelSignIn
        | BackendCommand::Shutdown(_) => {}
    }
}

struct SmokeDirGuard(PathBuf);

impl Drop for SmokeDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Live integration verification invoked via `--smoke-test`.
pub fn run_smoke_test_blocking() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(4)
        .thread_stack_size(512 * 1024)
        .build()?;
    rt.block_on(run_smoke_test())
}

pub async fn run_smoke_test() -> Result<()> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_profile = std::env::temp_dir().join(format!("am_gpui_smoke_{stamp}"));
    ensure_private_dir(&tmp_profile)?;
    let _dir_guard = SmokeDirGuard(tmp_profile.clone());

    let http_client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .user_agent(crate::chromium::CHROMIUM_USER_AGENT)
        .build()
        .ok();

    println!("[smoke] booting headless Chromium profile at {}", tmp_profile.display());
    let eng = HeadlessEngine::start(
        &tmp_profile,
        None,
        None,
        None,
        http_client.as_ref(),
        None,
    )
    .await?;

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

        let charts: ChartsFeed = eng.cdp.eval_as("window.__gpuiAm.fetchCharts()").await?;
        println!(
            "[smoke] Charts fetched: {} songs, {} albums, {} playlists",
            charts.songs.len(),
            charts.albums.len(),
            charts.playlists.len()
        );
        if charts.songs.is_empty() {
            return Err(anyhow!("Charts returned 0 songs"));
        }

        let search: SearchResults = eng
            .cdp
            .eval_as("window.__gpuiAm.search(\"Daft Punk\")")
            .await?;
        println!(
            "[smoke] Search 'Daft Punk': {} songs, {} albums, {} artists",
            search.songs.len(),
            search.albums.len(),
            search.artists.len()
        );
        if let Some(first) = search.songs.first() {
            println!("[smoke] First match: '{}' — {}", first.title, first.artist);
        }

        let nr: NewReleasesFeed = eng
            .cdp
            .eval_as("window.__gpuiAm.fetchNewReleases(false)")
            .await?;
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
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn cdp_wildcard_match(pattern: &str, text: &str) -> bool {
        let parts: Vec<&str> = pattern.split('*').collect();
        if parts.len() == 1 {
            return pattern == text;
        }
        let mut cursor = 0usize;
        if let Some(first) = parts.first()
            && !first.is_empty()
        {
            if !text.starts_with(first) {
                return false;
            }
            cursor = first.len();
        }
        for mid in &parts[1..parts.len() - 1] {
            if mid.is_empty() {
                continue;
            }
            let Some(pos) = text[cursor..].find(mid) else {
                return false;
            };
            cursor += pos + mid.len();
        }
        if let Some(last) = parts.last()
            && !last.is_empty()
        {
            return text[cursor..].ends_with(last);
        }
        true
    }

    #[test]
    fn test_smoke_dir_guard_cleanup_and_perms() {
        let tmp = std::env::temp_dir().join(format!(
            "am_gpui_smoke_guard_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::cache::ensure_private_dir(&tmp).unwrap();
        let mode = std::fs::metadata(&tmp).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        {
            let _guard = SmokeDirGuard(tmp.clone());
            assert!(tmp.exists());
        }
        assert!(!tmp.exists());
    }

    #[test]
    fn test_blocked_headless_urls_allow_media_and_api() {
        let allowed = [
            "https://music.apple.com/us/search",
            "https://js-cdn.music.apple.com/musickit/v3/amp/musickit.js",
            "https://api.music.apple.com/v1/me/library/songs?limit=100",
            "https://amp-api.music.apple.com/v1/catalog/us/charts?types=songs",
            "https://authorize.music.apple.com/woa",
            "https://play.itunes.apple.com/WebObjects/MZPlay.woa/hls/subscription/playlist.m3u8",
            "https://audio-ssl.itunes.apple.com/itunes-assets/chunk_01.m4s",
            "https://aod.itunes.apple.com/itunes-assets/preview.mp4",
        ];
        for url in allowed {
            assert!(
                !BLOCKED_HEADLESS_URLS
                    .iter()
                    .any(|pat| cdp_wildcard_match(pat, url)),
                "BLOCKED_HEADLESS_URLS falsely blocked media/API URL: {url}"
            );
        }

        let blocked = [
            "https://is1-ssl.mzstatic.com/image/thumb/Music/cover.jpg",
            "https://example.com/artwork.png?w=300",
            "https://example.com/font.woff2",
            "https://xp.apple.com/report/2/xp_amp_music",
        ];
        for url in blocked {
            assert!(
                BLOCKED_HEADLESS_URLS
                    .iter()
                    .any(|pat| cdp_wildcard_match(pat, url)),
                "Expected BLOCKED_HEADLESS_URLS to block: {url}"
            );
        }
    }

    #[test]
    fn test_encode_base64_and_extract_index_asset() {
        assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
        let html = r#"<script type="module" crossorigin src="/assets/index~Abc123.js"></script>"#;
        assert_eq!(
            extract_index_asset_path(html),
            Some("/assets/index~Abc123.js")
        );
        assert!(is_apple_cookie_domain(".music.apple.com"));
        assert!(is_apple_cookie_domain("apple.com"));
        assert!(!is_apple_cookie_domain("evilapple.com"));

        // Verify extract_dev_jwt accepts both {"typ":"JWT",...} and {"alg":"ES256",...} headers.
        let hdr = encode_base64(br#"{"typ":"JWT","alg":"ES256"}"#)
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_");
        let exp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 86_400;
        let payload = encode_base64(format!(r#"{{"iss":"APPLE","exp":{exp},"sub":"music"}}"#).as_bytes())
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_");
        let sig = "A".repeat(40);
        let jwt = format!("{hdr}.{payload}.{sig}");
        let bundle = format!("const k=\"{jwt}\";");
        assert_eq!(extract_dev_jwt(&bundle), Some(jwt.as_str()));
    }
}
