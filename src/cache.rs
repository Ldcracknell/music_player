use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, mpsc};
use tracing::{debug, warn};

use crate::model::{
    BackendEvent, RepeatMode, TrackLyrics, UserPreferences, artwork_cache_key, artwork_url_for_size,
};

const MAX_ARTWORK_BYTES: usize = 10 * 1024 * 1024;
const ARTWORK_MTIME_TOUCH_AGE: Duration = Duration::from_secs(24 * 3600);
const STALE_TMP_AGE: Duration = Duration::from_secs(60);
const MAX_CACHED_LYRICS_ROWS: usize = 200;
pub const DEFAULT_ARTWORK_MAX_BYTES: u64 = 200 * 1024 * 1024;
pub const DEFAULT_ARTWORK_MAX_FILES: usize = 4_000;
const PRUNE_EVERY_SAVES: usize = 64;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn ensure_private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("create dir {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("set 0700 permissions on {}", path.display()))?;
    Ok(())
}

pub fn app_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("apple-music-gpui")
}

pub fn app_cache_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("apple-music-gpui")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub expires: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AuthSession {
    pub music_user_token: String,
    pub storefront_id: String,
    pub cookies: Vec<SavedCookie>,
}

pub fn auth_session_path() -> PathBuf {
    app_data_dir().join("auth_session.json")
}

pub fn save_auth_session_at(path: &Path, session: &AuthSession) -> Result<()> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)
            .with_context(|| format!("create auth dir {}", parent.display()))?;
    }
    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_path = path.with_extension(format!("json.{pid}.{nanos}.{seq}.tmp"));
    let data = serde_json::to_vec_pretty(session)?;

    let res: Result<()> = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)
            .with_context(|| format!("create temp auth file {}", tmp_path.display()))?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    res
}

pub fn save_auth_session(session: &AuthSession) -> Result<()> {
    save_auth_session_at(&auth_session_path(), session)
}

pub fn load_auth_session_at(path: &Path) -> Result<Option<AuthSession>> {
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)
        .with_context(|| format!("read auth session {}", path.display()))?;
    let parsed = serde_json::from_str(&raw)
        .with_context(|| format!("parse auth session {}", path.display()))?;
    Ok(Some(parsed))
}

pub fn load_auth_session() -> Result<Option<AuthSession>> {
    load_auth_session_at(&auth_session_path())
}

pub fn clear_auth_session_at(path: &Path) -> Result<()> {
    if path.exists() {
        fs::remove_file(path)
            .with_context(|| format!("remove auth session {}", path.display()))?;
    }
    Ok(())
}

pub fn clear_auth_session() -> Result<()> {
    clear_auth_session_at(&auth_session_path())
}

pub mod keys {
    pub const LIBRARY_SONGS: &str = "library_songs";
    pub const LIBRARY_ALBUMS: &str = "library_albums";
    pub const LIBRARY_ARTISTS: &str = "library_artists";
    pub const LIBRARY_PLAYLISTS: &str = "library_playlists";
    pub const HOME_FEED: &str = "home_feed";
    pub const NEW_RELEASES_FEED: &str = "new_releases_feed";
    pub const CHARTS_FEED: &str = "charts_feed";

    pub const META_VOLUME: &str = "volume";
    pub const META_UNMUTED_VOLUME: &str = "unmuted_volume";
    pub const META_SHUFFLE: &str = "shuffle";
    pub const META_REPEAT: &str = "repeat";
    pub const META_STOREFRONT: &str = "storefront";
    pub const META_WAS_AUTHORIZED: &str = "was_authorized";
    pub const META_LAST_ROUTE: &str = "last_route";
    pub const META_RIGHT_PANEL: &str = "right_panel";
}

#[derive(Clone)]
pub struct LibraryCache {
    conn: Arc<Mutex<Connection>>,
}

impl LibraryCache {
    pub fn open() -> Result<Self> {
        let dir = app_cache_dir();
        ensure_private_dir(&dir)?;
        Self::open_with_recovery(&dir.join("library.db"))
    }

    pub fn open_with_recovery(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            ensure_private_dir(parent)?;
        }
        match Self::open_at(db_path) {
            Ok(c) => Ok(c),
            Err(err) => {
                let is_corrupt = err.chain().any(|cause| {
                    matches!(
                        cause.downcast_ref::<rusqlite::Error>(),
                        Some(rusqlite::Error::SqliteFailure(ffi_err, _))
                        if matches!(ffi_err.code, ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
                    )
                });
                if is_corrupt {
                    warn!("corrupt library.db detected ({err:#}); removing and recreating");
                    let _ = fs::remove_file(db_path);
                    if let Some(fname) = db_path.file_name().and_then(|s| s.to_str())
                        && let Some(parent) = db_path.parent()
                    {
                        let _ = fs::remove_file(parent.join(format!("{fname}-wal")));
                        let _ = fs::remove_file(parent.join(format!("{fname}-shm")));
                    }
                    Self::open_at(db_path)
                } else {
                    Err(err)
                }
            }
        }
    }

    pub fn open_at(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            ensure_private_dir(parent)?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("open sqlite db {}", db_path.display()))?;
        let _ = fs::set_permissions(db_path, fs::Permissions::from_mode(0o600));
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS kv_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS cache_blobs (
                key TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS lyrics_cache (
                track_id TEXT PRIMARY KEY,
                json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn load_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT json FROM cache_blobs WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(text) => {
                let parsed = serde_json::from_str(&text)
                    .with_context(|| format!("deserialize cached blob '{key}'"))?;
                Ok(Some(parsed))
            }
            None => Ok(None),
        }
    }

    pub fn load_json_or_purge<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        match self.load_json::<T>(key) {
            Ok(opt) => opt,
            Err(err) => {
                warn!("purging corrupt cache blob '{key}': {err:#}");
                if let Ok(conn) = self.conn.lock() {
                    let _ = conn.execute("DELETE FROM cache_blobs WHERE key = ?1", params![key]);
                }
                None
            }
        }
    }

    pub fn save_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value)?;
        let now = unix_now_secs();
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        conn.execute(
            "INSERT INTO cache_blobs (key, json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            params![key, json, now],
        )?;
        Ok(())
    }

    pub fn save_json_async<T: Serialize + Send + Sync + 'static>(
        &self,
        key: &'static str,
        value: Arc<T>,
    ) {
        let cache = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = cache.save_json(key, value.as_ref()) {
                warn!("failed to save cache blob '{key}': {err:#}");
            }
        });
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let val = conn
            .query_row(
                "SELECT value FROM kv_meta WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        conn.execute(
            "INSERT INTO kv_meta (key, value)
             VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn set_meta_async(&self, key: &'static str, value: String) {
        let cache = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = cache.set_meta(key, &value) {
                warn!("failed to persist meta '{key}': {err:#}");
            }
        });
    }

    pub fn load_preferences(&self) -> UserPreferences {
        let mut prefs = UserPreferences::default();
        if let Ok(Some(v)) = self.get_meta(keys::META_VOLUME)
            && let Ok(parsed) = v.parse::<f64>()
            && parsed.is_finite()
        {
            prefs.volume = Some(parsed.clamp(0.0, 1.0));
        }
        if let Ok(Some(v)) = self.get_meta(keys::META_UNMUTED_VOLUME)
            && let Ok(parsed) = v.parse::<f64>()
            && parsed.is_finite()
        {
            prefs.unmuted_volume = Some(parsed.clamp(0.05, 1.0));
        }
        if let Ok(Some(v)) = self.get_meta(keys::META_SHUFFLE) {
            prefs.shuffle = match v.as_str() {
                "true" | "1" | "songs" => Some(true),
                "false" | "0" | "off" => Some(false),
                _ => None,
            };
        }
        if let Ok(Some(v)) = self.get_meta(keys::META_REPEAT) {
            prefs.repeat = match v.as_str() {
                "one" => Some(RepeatMode::One),
                "all" => Some(RepeatMode::All),
                "none" => Some(RepeatMode::None),
                _ => None,
            };
        }
        if let Ok(Some(v)) = self.get_meta(keys::META_STOREFRONT)
            && !v.trim().is_empty()
        {
            prefs.storefront_id = Some(v);
        }
        if let Ok(Some(v)) = self.get_meta(keys::META_WAS_AUTHORIZED) {
            prefs.was_authorized = v == "true";
        }
        if let Ok(Some(v)) = self.get_meta(keys::META_LAST_ROUTE)
            && !v.trim().is_empty()
        {
            prefs.last_route = Some(v);
        }
        if let Ok(Some(v)) = self.get_meta(keys::META_RIGHT_PANEL) {
            prefs.right_panel = Some(v);
        }
        prefs
    }

    pub fn load_lyrics(&self, track_id: &str) -> Option<TrackLyrics> {
        let conn = self.conn.lock().ok()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT json FROM lyrics_cache WHERE track_id = ?1",
                params![track_id],
                |row| row.get(0),
            )
            .optional()
            .ok()??;
        let text = raw?;
        match serde_json::from_str::<TrackLyrics>(&text) {
            Ok(parsed) => Some(parsed),
            Err(err) => {
                warn!("purging corrupt cached lyrics for '{track_id}': {err}");
                let _ = conn.execute(
                    "DELETE FROM lyrics_cache WHERE track_id = ?1",
                    params![track_id],
                );
                None
            }
        }
    }

    pub fn save_lyrics(&self, track_id: &str, lyrics: &TrackLyrics) -> Result<()> {
        let json = serde_json::to_string(lyrics)?;
        let now = unix_now_secs();
        let mut conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO lyrics_cache (track_id, json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(track_id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            params![track_id, json, now],
        )?;
        tx.execute(
            "DELETE FROM lyrics_cache WHERE track_id NOT IN (
                SELECT track_id FROM lyrics_cache ORDER BY updated_at DESC LIMIT ?1
             )",
            params![MAX_CACHED_LYRICS_ROWS as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_lyrics_async(&self, track_id: String, lyrics: TrackLyrics) {
        let cache = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = cache.save_lyrics(&track_id, &lyrics) {
                warn!("failed to cache lyrics for '{track_id}': {err:#}");
            }
        });
    }

    pub fn clear_user_library(&self) -> Result<()> {
        let mut conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM cache_blobs WHERE key IN (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                keys::LIBRARY_SONGS,
                keys::LIBRARY_ALBUMS,
                keys::LIBRARY_ARTISTS,
                keys::LIBRARY_PLAYLISTS,
                keys::HOME_FEED,
                keys::NEW_RELEASES_FEED
            ],
        )?;
        tx.execute("DELETE FROM lyrics_cache", [])?;
        tx.execute(
            "DELETE FROM kv_meta WHERE key = ?1",
            params![keys::META_WAS_AUTHORIZED],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn is_valid_image_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 8 {
        return false;
    }
    // JPEG
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return true;
    }
    // PNG
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return true;
    }
    // WebP (RIFF....WEBP)
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return true;
    }
    // GIF
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return true;
    }
    false
}

struct InFlightGuard {
    key: String,
    set: Arc<Mutex<HashSet<String>>>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.key);
        }
    }
}

#[derive(Clone)]
pub struct ArtworkCache {
    dir: PathBuf,
    client: reqwest::Client,
    semaphore: Arc<Semaphore>,
    in_flight: Arc<Mutex<HashSet<String>>>,
    saves_since_prune: Arc<AtomicUsize>,
}

impl ArtworkCache {
    pub fn open_default() -> Result<Self> {
        Self::new(app_cache_dir().join("artwork"))
    }

    pub fn new(dir: PathBuf) -> Result<Self> {
        ensure_private_dir(&dir)
            .with_context(|| format!("create artwork dir {}", dir.display()))?;
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(60))
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36")
            .build()?;
        Ok(Self {
            dir,
            client,
            semaphore: Arc::new(Semaphore::new(8)),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            saves_since_prune: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn path_for_key(&self, cache_key: &str) -> PathBuf {
        self.dir.join(format!("{cache_key}.jpg"))
    }

    pub fn lookup_existing(&self, template_url: &str, size: u32) -> Option<PathBuf> {
        if template_url.trim().is_empty() {
            return None;
        }
        let key = artwork_cache_key(template_url, size);
        let path = self.path_for_key(&key);
        let meta = fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() == 0 {
            return None;
        }
        if let Ok(modified) = meta.modified()
            && let Ok(age) = modified.elapsed()
            && age >= ARTWORK_MTIME_TOUCH_AGE
            && let Ok(f) = fs::OpenOptions::new().write(true).open(&path)
        {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(path)
    }

    pub fn prune(&self, max_bytes: u64, max_files: usize) -> Result<usize> {
        let mut jpgs: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total_bytes: u64 = 0;

        for entry in fs::read_dir(&self.dir)? {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.ends_with(".tmp") {
                let is_stale = meta
                    .modified()
                    .ok()
                    .and_then(|m| m.elapsed().ok())
                    .is_some_and(|e| e >= STALE_TMP_AGE);
                if is_stale {
                    let _ = fs::remove_file(&path);
                }
                continue;
            }
            let len = meta.len();
            if len == 0 {
                let _ = fs::remove_file(&path);
                continue;
            }
            total_bytes = total_bytes.saturating_add(len);
            let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
            jpgs.push((path, len, mtime));
        }

        if total_bytes <= max_bytes && jpgs.len() <= max_files {
            return Ok(0);
        }

        let target_bytes = max_bytes.saturating_mul(8) / 10;
        let target_files = max_files.saturating_mul(8) / 10;
        jpgs.sort_by_key(|(_, _, mtime)| *mtime);

        let mut remaining_files = jpgs.len();
        let mut removed = 0;
        for (path, len, _) in jpgs {
            if total_bytes <= target_bytes && remaining_files <= target_files {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total_bytes = total_bytes.saturating_sub(len);
                remaining_files = remaining_files.saturating_sub(1);
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn prune_default_async(&self) {
        let cache = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Ok(removed) = cache.prune(DEFAULT_ARTWORK_MAX_BYTES, DEFAULT_ARTWORK_MAX_FILES)
                && removed > 0
            {
                debug!("pruned {removed} old artwork files");
            }
        });
    }

    pub fn request_download(
        &self,
        template_url: String,
        size: u32,
        event_tx: async_channel::Sender<BackendEvent>,
    ) {
        self.request_download_with_hook(template_url, size, event_tx, None);
    }

    pub fn request_download_with_hook(
        &self,
        template_url: String,
        size: u32,
        event_tx: async_channel::Sender<BackendEvent>,
        on_ready_hook: Option<(String, mpsc::UnboundedSender<(String, PathBuf)>)>,
    ) {
        let resolved = artwork_url_for_size(&template_url, size);
        if resolved.is_empty()
            || (!resolved.starts_with("http://") && !resolved.starts_with("https://"))
        {
            return;
        }

        let cache_key = artwork_cache_key(&template_url, size);
        let target_path = self.path_for_key(&cache_key);
        if let Ok(meta) = fs::metadata(&target_path)
            && meta.is_file()
            && meta.len() > 0
        {
            let _ = event_tx.try_send(BackendEvent::ArtworkReady {
                cache_key,
                path: target_path,
            });
            return;
        }

        {
            let Ok(mut guard) = self.in_flight.lock() else {
                return;
            };
            if !guard.insert(cache_key.clone()) {
                return;
            }
        }

        let client = self.client.clone();
        let semaphore = self.semaphore.clone();
        let in_flight = self.in_flight.clone();
        let self_clone = self.clone();

        tokio::spawn(async move {
            let _guard = InFlightGuard {
                key: cache_key.clone(),
                set: in_flight,
            };

            let Ok(_permit) = semaphore.acquire_owned().await else {
                let _ = event_tx
                    .send(BackendEvent::ArtworkFailed { cache_key })
                    .await;
                return;
            };

            let result = fetch_and_save(&client, &resolved, &target_path).await;
            match result {
                Ok(true) => {
                    debug!("cached artwork {}", cache_key);
                    if let Some((play_id, hook_tx)) = on_ready_hook {
                        let _ = hook_tx.send((play_id, target_path.clone()));
                    }
                    let _ = event_tx
                        .send(BackendEvent::ArtworkReady {
                            cache_key,
                            path: target_path,
                        })
                        .await;
                    let count = self_clone.saves_since_prune.fetch_add(1, Ordering::Relaxed) + 1;
                    if count.is_multiple_of(PRUNE_EVERY_SAVES) {
                        self_clone.prune_default_async();
                    }
                }
                Ok(false) => {
                    let _ = event_tx
                        .send(BackendEvent::ArtworkFailed { cache_key })
                        .await;
                }
                Err(err) => {
                    warn!("artwork fetch failed for {}: {err:#}", resolved);
                    let _ = event_tx
                        .send(BackendEvent::ArtworkFailed { cache_key })
                        .await;
                }
            }
        });
    }
}

async fn fetch_and_save(client: &reqwest::Client, url: &str, target: &Path) -> Result<bool> {
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Ok(false);
    }
    if let Some(len) = resp.content_length()
        && len as usize > MAX_ARTWORK_BYTES
    {
        return Ok(false);
    }
    let bytes = resp.bytes().await?;
    if bytes.is_empty() || bytes.len() > MAX_ARTWORK_BYTES || !is_valid_image_bytes(&bytes) {
        return Ok(false);
    }

    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = target.with_extension(format!("jpg.{pid}.{seq}.tmp"));
    let target_buf = target.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<()> {
        let res = (|| -> Result<()> {
            let mut f = File::create(&tmp_path)?;
            f.write_all(&bytes)?;
            drop(f);
            fs::rename(&tmp_path, &target_buf)?;
            Ok(())
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        res
    })
    .await??;

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Album, NewReleasesFeed, Track};

    #[test]
    fn test_library_cache_roundtrip_and_clear() {
        let tmp = std::env::temp_dir().join(format!(
            "am_gpui_cache_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db_path = tmp.join("library.db");
        let cache = LibraryCache::open_at(&db_path).unwrap();

        let songs = vec![Track {
            id: "1".into(),
            catalog_id: Some("100".into()),
            play_id: "1".into(),
            title: "Veridis Quo".into(),
            artist: "Daft Punk".into(),
            album: "Discovery".into(),
            duration_ms: 345_000,
            is_library: true,
            ..Default::default()
        }];
        let new_releases = NewReleasesFeed {
            for_you: vec![Album {
                id: "99".into(),
                name: "Latest Release".into(),
                artist: "Artist".into(),
                release_date: Some("2026-12-11".into()),
                ..Default::default()
            }],
            ..Default::default()
        };

        cache.save_json(keys::LIBRARY_SONGS, &songs).unwrap();
        cache.save_json(keys::NEW_RELEASES_FEED, &new_releases).unwrap();
        cache.save_json(keys::CHARTS_FEED, &songs).unwrap();
        cache.set_meta(keys::META_VOLUME, "0.65").unwrap();
        cache.set_meta(keys::META_WAS_AUTHORIZED, "true").unwrap();

        let loaded: Vec<Track> = cache.load_json(keys::LIBRARY_SONGS).unwrap().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "Veridis Quo");
        let loaded_nr: NewReleasesFeed = cache.load_json(keys::NEW_RELEASES_FEED).unwrap().unwrap();
        assert_eq!(loaded_nr, new_releases);
        assert_eq!(cache.get_meta(keys::META_VOLUME).unwrap().as_deref(), Some("0.65"));

        cache.clear_user_library().unwrap();
        let cleared: Option<Vec<Track>> = cache.load_json(keys::LIBRARY_SONGS).unwrap();
        assert!(cleared.is_none());
        let cleared_nr: Option<NewReleasesFeed> = cache.load_json(keys::NEW_RELEASES_FEED).unwrap();
        assert!(cleared_nr.is_none());
        // Charts and user volume preference remain intact across sign-out.
        let charts_still: Option<Vec<Track>> = cache.load_json(keys::CHARTS_FEED).unwrap();
        assert!(charts_still.is_some());
        assert_eq!(cache.get_meta(keys::META_VOLUME).unwrap().as_deref(), Some("0.65"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_artwork_cache_lookup() {
        let tmp = std::env::temp_dir().join(format!(
            "am_gpui_art_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let art = ArtworkCache::new(tmp.clone()).unwrap();
        let tpl = "https://is1-ssl.mzstatic.com/image/thumb/x/{w}x{h}bb.jpg";
        assert!(art.lookup_existing(tpl, 128).is_none());

        let key = artwork_cache_key(tpl, 128);
        let path = art.path_for_key(&key);
        fs::write(&path, b"fakejpg").unwrap();
        assert_eq!(art.lookup_existing(tpl, 128).as_deref(), Some(path.as_path()));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_auth_session_roundtrip_and_permissions() {
        let tmp = std::env::temp_dir().join(format!(
            "am_gpui_auth_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = tmp.join("auth_session.json");
        assert!(load_auth_session_at(&path).unwrap().is_none());

        let session = AuthSession {
            music_user_token: "test-token-value".into(),
            storefront_id: "us".into(),
            cookies: vec![SavedCookie {
                name: "media-user-token".into(),
                value: "test-token-value".into(),
                domain: ".music.apple.com".into(),
                path: "/".into(),
                secure: true,
                http_only: false,
                expires: 1_900_000_000.0,
            }],
        };

        save_auth_session_at(&path, &session).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let loaded = load_auth_session_at(&path).unwrap().unwrap();
        assert_eq!(loaded, session);

        clear_auth_session_at(&path).unwrap();
        assert!(load_auth_session_at(&path).unwrap().is_none());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_library_cache_corruption_recovery() {
        let tmp = std::env::temp_dir().join(format!(
            "am_gpui_corrupt_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        ensure_private_dir(&tmp).unwrap();
        let db_path = tmp.join("library.db");
        fs::write(&db_path, b"this is definitely not a valid sqlite database header").unwrap();

        let cache = LibraryCache::open_with_recovery(&db_path).unwrap();
        cache.set_meta("recovered", "yes").unwrap();
        assert_eq!(cache.get_meta("recovered").unwrap().as_deref(), Some("yes"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_lyrics_cache_and_preferences() {
        use crate::model::{LyricLine, RepeatMode, TrackLyrics};
        let tmp = std::env::temp_dir().join(format!(
            "am_gpui_lyrics_prefs_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = LibraryCache::open_at(&tmp.join("library.db")).unwrap();

        let lyrics = TrackLyrics {
            track_id: "track-42".into(),
            is_synced: true,
            lines: vec![LyricLine {
                begin_secs: 1.5,
                end_secs: 4.0,
                text: "Hello world".into(),
            }],
        };
        cache.save_lyrics("track-42", &lyrics).unwrap();
        assert_eq!(cache.load_lyrics("track-42"), Some(lyrics));

        // Corrupt JSON blob gets purged automatically on load_json_or_purge.
        {
            let conn = cache.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO cache_blobs (key, json, updated_at) VALUES (?1, ?2, ?3)",
                params![keys::HOME_FEED, "{not valid json", 0],
            )
            .unwrap();
        }
        assert!(
            cache
                .load_json_or_purge::<crate::model::HomeFeed>(keys::HOME_FEED)
                .is_none()
        );

        cache.set_meta(keys::META_VOLUME, "0.42").unwrap();
        cache.set_meta(keys::META_UNMUTED_VOLUME, "0.75").unwrap();
        cache.set_meta(keys::META_SHUFFLE, "true").unwrap();
        cache.set_meta(keys::META_REPEAT, "one").unwrap();
        cache.set_meta(keys::META_STOREFRONT, "gb").unwrap();
        cache.set_meta(keys::META_WAS_AUTHORIZED, "true").unwrap();
        cache.set_meta(keys::META_LAST_ROUTE, "new_releases").unwrap();
        cache.set_meta(keys::META_RIGHT_PANEL, "lyrics").unwrap();

        let prefs = cache.load_preferences();
        assert_eq!(prefs.volume, Some(0.42));
        assert_eq!(prefs.unmuted_volume, Some(0.75));
        assert_eq!(prefs.shuffle, Some(true));
        assert_eq!(prefs.repeat, Some(RepeatMode::One));
        assert_eq!(prefs.storefront_id.as_deref(), Some("gb"));
        assert!(prefs.was_authorized);
        assert_eq!(prefs.last_route.as_deref(), Some("new_releases"));
        assert_eq!(prefs.right_panel.as_deref(), Some("lyrics"));

        cache.clear_user_library().unwrap();
        assert!(cache.load_lyrics("track-42").is_none());
        assert_eq!(cache.load_preferences().volume, Some(0.42));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_is_valid_image_bytes() {
        assert!(is_valid_image_bytes(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2, 3]));
        assert!(is_valid_image_bytes(b"\x89PNG\r\n\x1a\nxxxx"));
        assert!(is_valid_image_bytes(b"GIF89a......"));
        assert!(is_valid_image_bytes(b"RIFF\x00\x00\x00\x00WEBP"));
        assert!(!is_valid_image_bytes(b"\x00\x00\x00\x18ftypavif"));
        assert!(!is_valid_image_bytes(b"<!DOCTYPE html><html>"));
        assert!(!is_valid_image_bytes(b"tiny"));
        assert!(!is_valid_image_bytes(b""));
    }

    #[test]
    fn test_artwork_cache_prune() {
        let tmp = std::env::temp_dir().join(format!(
            "am_gpui_prune_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let art = ArtworkCache::new(tmp.clone()).unwrap();

        for i in 0..5u64 {
            let p = art.path_for_key(&format!("art_{i}"));
            let mut f = File::create(&p).unwrap();
            f.write_all(&[0xFFu8; 100]).unwrap();
            f.set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000 + i * 100))
                .unwrap();
        }

        // Byte cap (250 bytes -> allows at most 2x100B files) & count cap.
        let removed = art.prune(250, 3).unwrap();
        assert_eq!(removed, 3);
        assert!(!art.path_for_key("art_0").exists());
        assert!(!art.path_for_key("art_1").exists());
        assert!(!art.path_for_key("art_2").exists());
        assert!(art.path_for_key("art_3").exists());
        assert!(art.path_for_key("art_4").exists());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_in_flight_guard_drop_cleans_up() {
        let set = Arc::new(Mutex::new(HashSet::new()));
        {
            set.lock().unwrap().insert("k1".into());
            let _guard = InFlightGuard {
                key: "k1".into(),
                set: Arc::clone(&set),
            };
            assert!(set.lock().unwrap().contains("k1"));
        }
        assert!(!set.lock().unwrap().contains("k1"));

        set.lock().unwrap().insert("k2".into());
        let set_panic = Arc::clone(&set);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = InFlightGuard {
                key: "k2".into(),
                set: set_panic,
            };
            panic!("boom");
        }));
        assert!(res.is_err());
        assert!(!set.lock().unwrap().contains("k2"));
    }
}
