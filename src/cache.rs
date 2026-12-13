use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use gpui::SharedString;
use image::imageops::FilterType;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
#[cfg(test)]
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, mpsc};
use tracing::{debug, warn};

use crate::model::{
    BackendEvent, ChartsFeed, HomeFeed, NewReleasesFeed, RepeatMode, Track, TrackLyrics, Album,
    Artist, Playlist, UserPreferences, artwork_cache_key_u64, artwork_url_for_size,
    effective_artwork_bucket,
};

const MAX_ARTWORK_BYTES: usize = 4 * 1024 * 1024;
const MAX_NON_TEMPLATED_ARTWORK_DIM: u32 = 320;
const ARTWORK_MTIME_TOUCH_AGE_DAYS: i64 = 1;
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
    let data = serde_json::to_vec(session)?;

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
    let raw = fs::read(path).with_context(|| format!("read auth session {}", path.display()))?;
    let parsed = serde_json::from_slice(&raw)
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

/// Pure-Rust base64url JWT `exp` check against wall clock + `min_secs` safety margin.
pub fn jwt_has_remaining_ttl(token: &str, min_secs: u64) -> bool {
    let Some(payload_b64) = token.split('.').nth(1) else {
        return false;
    };
    let Some(decoded) = decode_base64url(payload_b64) else {
        return false;
    };
    #[derive(Deserialize)]
    struct Claims {
        exp: Option<u64>,
    }
    let Ok(claims) = serde_json::from_slice::<Claims>(&decoded) else {
        return false;
    };
    let Some(exp) = claims.exp else {
        return false;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    exp > now.saturating_add(min_secs)
}

fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let bytes = input.trim_end_matches('=').as_bytes();
    if bytes.is_empty() || bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for &b in bytes {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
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
    pub const META_DEV_TOKEN: &str = "dev_token";
}

#[derive(Default)]
pub struct StartupCacheData {
    pub prefs: UserPreferences,
    pub dev_token: Option<String>,
    pub auth_session: Option<AuthSession>,
    pub library_songs: Option<Arc<[Track]>>,
    pub library_albums: Option<Arc<[Album]>>,
    pub library_artists: Option<Arc<[Artist]>>,
    pub library_playlists: Option<Arc<[Playlist]>>,
    pub home: Option<Arc<HomeFeed>>,
    pub new_releases: Option<Arc<NewReleasesFeed>>,
    pub charts: Option<Arc<ChartsFeed>>,
    pub library_songs_age_secs: Option<u64>,
}

#[derive(Clone)]
pub struct LibraryCache {
    conn: Arc<Mutex<Connection>>,
}

impl LibraryCache {
    pub fn open() -> Result<Self> {
        let dir = app_cache_dir();
        Self::open_with_recovery(&dir.join("library.db"))
    }

    pub fn open_with_recovery(db_path: &Path) -> Result<Self> {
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
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA cache_size = -512;
            PRAGMA temp_store = MEMORY;
            PRAGMA mmap_size = 0;
            PRAGMA journal_size_limit = 2097152;
            PRAGMA auto_vacuum = INCREMENTAL;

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
            CREATE INDEX IF NOT EXISTS idx_lyrics_updated_at ON lyrics_cache(updated_at DESC);
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

#[cfg(test)]
    pub fn load_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let raw: Option<Vec<u8>> = {
            let conn = self
                .conn
                .lock()
                .map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
            let mut stmt = conn.prepare_cached("SELECT json FROM cache_blobs WHERE key = ?1")?;
            stmt.query_row(params![key], |row| Ok(row.get_ref(0)?.as_bytes()?.to_vec()))
                .optional()?
        };
        match raw {
            Some(bytes) => {
                let parsed = serde_json::from_slice(&bytes)
                    .with_context(|| format!("deserialize cached blob '{key}'"))?;
                Ok(Some(parsed))
            }
            None => Ok(None),
        }
    }

#[cfg(test)]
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

#[cfg(test)]
    pub fn load_blob_age_secs(&self, key: &str) -> Option<u64> {
        let conn = self.conn.lock().ok()?;
        let mut stmt = conn
            .prepare_cached("SELECT updated_at FROM cache_blobs WHERE key = ?1")
            .ok()?;
        let updated_at: Option<i64> = stmt
            .query_row(params![key], |row| row.get(0))
            .optional()
            .ok()??;
        let ts = updated_at?;
        Some(unix_now_secs().saturating_sub(ts) as u64)
    }

    /// Load startup prefs, dev_token, and all cached blobs in minimal SQLite round-trips.
    pub fn load_startup_bundle(&self, include_user_library: bool) -> StartupCacheData {
        let mut out = StartupCacheData::default();
        let (prefs, dev_token) = self.load_preferences_and_token();
        out.prefs = prefs;
        out.dev_token = dev_token;
        out.auth_session = load_auth_session().ok().flatten();

        let blobs: Vec<(String, Vec<u8>, i64)> = {
            let Ok(conn) = self.conn.lock() else {
                return out;
            };
            let Ok(mut stmt) = conn.prepare_cached("SELECT key, json, updated_at FROM cache_blobs") else {
                return out;
            };
            let Ok(rows) = stmt.query_map([], |row| {
                let key: String = row.get(0)?;
                let json = row.get_ref(1)?.as_bytes()?.to_vec();
                let updated_at: i64 = row.get(2)?;
                Ok((key, json, updated_at))
            }) else {
                return out;
            };
            let mut collected = Vec::new();
            for row in rows.flatten() {
                collected.push(row);
            }
            let _ = conn.execute_batch("PRAGMA shrink_memory;");
            collected
        };

        let now = unix_now_secs();
        let mut corrupt_keys = Vec::new();
        for (key, bytes, updated_at) in blobs {
            match key.as_str() {
                keys::CHARTS_FEED => match serde_json::from_slice::<ChartsFeed>(&bytes) {
                    Ok(v) => out.charts = Some(Arc::new(v)),
                    Err(_) => corrupt_keys.push(key),
                },
                keys::HOME_FEED if include_user_library => {
                    match serde_json::from_slice::<HomeFeed>(&bytes) {
                        Ok(v) => out.home = Some(Arc::new(v)),
                        Err(_) => corrupt_keys.push(key),
                    }
                }
                keys::NEW_RELEASES_FEED if include_user_library => {
                    match serde_json::from_slice::<NewReleasesFeed>(&bytes) {
                        Ok(v) => out.new_releases = Some(Arc::new(v)),
                        Err(_) => corrupt_keys.push(key),
                    }
                }
                keys::LIBRARY_SONGS if include_user_library => {
                    match serde_json::from_slice::<Arc<[Track]>>(&bytes) {
                        Ok(v) => {
                            out.library_songs = Some(v);
                            out.library_songs_age_secs =
                                Some(now.saturating_sub(updated_at) as u64);
                        }
                        Err(_) => corrupt_keys.push(key),
                    }
                }
                keys::LIBRARY_ALBUMS if include_user_library => {
                    match serde_json::from_slice::<Arc<[Album]>>(&bytes) {
                        Ok(v) => out.library_albums = Some(v),
                        Err(_) => corrupt_keys.push(key),
                    }
                }
                keys::LIBRARY_ARTISTS if include_user_library => {
                    match serde_json::from_slice::<Arc<[Artist]>>(&bytes) {
                        Ok(v) => out.library_artists = Some(v),
                        Err(_) => corrupt_keys.push(key),
                    }
                }
                keys::LIBRARY_PLAYLISTS if include_user_library => {
                    match serde_json::from_slice::<Arc<[Playlist]>>(&bytes) {
                        Ok(v) => out.library_playlists = Some(v),
                        Err(_) => corrupt_keys.push(key),
                    }
                }
                _ => {}
            }
        }
        if !corrupt_keys.is_empty()
            && let Ok(mut conn) = self.conn.lock()
            && let Ok(tx) = conn.transaction()
        {
            for k in corrupt_keys {
                let _ = tx.execute("DELETE FROM cache_blobs WHERE key = ?1", params![k]);
            }
            let _ = tx.commit();
        }
        out
    }

    pub fn save_json<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value)?;
        let now = unix_now_secs();
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let mut stmt = conn.prepare_cached(
            "INSERT INTO cache_blobs (key, json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at
             WHERE cache_blobs.json IS NOT excluded.json",
        )?;
        stmt.execute(params![key, json, now])?;
        if json.len() >= 16_384 {
            let _ = conn.execute_batch("PRAGMA shrink_memory;");
        }
        Ok(())
    }

    pub fn save_json_async<T: Serialize + ?Sized + Send + Sync + 'static>(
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

#[cfg(test)]
    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let mut stmt = conn.prepare_cached("SELECT value FROM kv_meta WHERE key = ?1")?;
        let val = stmt.query_row(params![key], |row| row.get(0)).optional()?;
        Ok(val)
    }

#[cfg(test)]
    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let mut stmt = conn.prepare_cached(
            "INSERT INTO kv_meta (key, value)
             VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value
             WHERE kv_meta.value IS NOT excluded.value",
        )?;
        stmt.execute(params![key, value])?;
        Ok(())
    }

    pub fn set_meta_batch(&self, pairs: &[(&str, &str)]) -> Result<()> {
        if pairs.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO kv_meta (key, value)
                 VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value
                 WHERE kv_meta.value IS NOT excluded.value",
            )?;
            for (k, v) in pairs {
                stmt.execute(params![k, v])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_meta_batch_async(&self, pairs: Vec<(&'static str, String)>) {
        if pairs.is_empty() {
            return;
        }
        let cache = self.clone();
        tokio::task::spawn_blocking(move || {
            let borrowed: Vec<(&str, &str)> =
                pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            if let Err(err) = cache.set_meta_batch(&borrowed) {
                warn!("failed to persist meta batch: {err:#}");
            }
        });
    }

    #[cfg(test)]
    pub fn load_preferences(&self) -> UserPreferences {
        self.load_preferences_and_token().0
    }

    pub fn load_preferences_and_token(&self) -> (UserPreferences, Option<String>) {
        let mut prefs = UserPreferences::default();
        let mut dev_token = None;

        let Ok(conn) = self.conn.lock() else {
            return (prefs, dev_token);
        };
        let Ok(mut stmt) = conn.prepare_cached("SELECT key, value FROM kv_meta") else {
            return (prefs, dev_token);
        };
        let Ok(rows) = stmt.query_map([], |row| {
            let k: String = row.get(0)?;
            let v: String = row.get(1)?;
            Ok((k, v))
        }) else {
            return (prefs, dev_token);
        };

        for (k, v) in rows.flatten() {
            match k.as_str() {
                keys::META_VOLUME => {
                    if let Ok(parsed) = v.parse::<f64>()
                        && parsed.is_finite()
                    {
                        prefs.volume = Some(parsed.clamp(0.0, 1.0));
                    }
                }
                keys::META_UNMUTED_VOLUME => {
                    if let Ok(parsed) = v.parse::<f64>()
                        && parsed.is_finite()
                    {
                        prefs.unmuted_volume = Some(parsed.clamp(0.05, 1.0));
                    }
                }
                keys::META_SHUFFLE => {
                    prefs.shuffle = match v.as_str() {
                        "true" | "1" | "songs" => Some(true),
                        "false" | "0" | "off" => Some(false),
                        _ => None,
                    };
                }
                keys::META_REPEAT => {
                    prefs.repeat = match v.as_str() {
                        "one" => Some(RepeatMode::One),
                        "all" => Some(RepeatMode::All),
                        "none" => Some(RepeatMode::None),
                        _ => None,
                    };
                }
                keys::META_STOREFRONT => {
                    if !v.trim().is_empty() {
                        prefs.storefront_id = Some(v);
                    }
                }
                keys::META_WAS_AUTHORIZED => {
                    prefs.was_authorized = v == "true";
                }
                keys::META_LAST_ROUTE => {
                    if !v.trim().is_empty() {
                        prefs.last_route = Some(v);
                    }
                }
                keys::META_RIGHT_PANEL => {
                    prefs.right_panel = Some(v);
                }
                keys::META_DEV_TOKEN if !v.trim().is_empty() => {
                    dev_token = Some(v);
                }
                _ => {}
            }
        }
        (prefs, dev_token)
    }

    pub fn load_lyrics(&self, track_id: &str) -> Option<TrackLyrics> {
        let raw: Option<Vec<u8>> = {
            let conn = self.conn.lock().ok()?;
            let mut stmt = conn
                .prepare_cached("SELECT json FROM lyrics_cache WHERE track_id = ?1")
                .ok()?;
            stmt.query_row(params![track_id], |row| Ok(row.get_ref(0)?.as_bytes()?.to_vec()))
                .optional()
                .ok()?
        };
        let bytes = raw?;
        match serde_json::from_slice::<TrackLyrics>(&bytes) {
            Ok(parsed) => Some(parsed),
            Err(err) => {
                warn!("purging corrupt cached lyrics for '{track_id}': {err}");
                if let Ok(conn) = self.conn.lock() {
                    let _ = conn.execute(
                        "DELETE FROM lyrics_cache WHERE track_id = ?1",
                        params![track_id],
                    );
                }
                None
            }
        }
    }

    pub fn save_lyrics(&self, track_id: &str, lyrics: &TrackLyrics) -> Result<()> {
        let json = serde_json::to_string(lyrics)?;
        let now = unix_now_secs();
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        let tx = conn.transaction()?;
        {
            let mut upsert = tx.prepare_cached(
                "INSERT INTO lyrics_cache (track_id, json, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(track_id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            )?;
            upsert.execute(params![track_id, json, now])?;

            let mut evict = tx.prepare_cached(
                "DELETE FROM lyrics_cache WHERE rowid IN (
                    SELECT rowid FROM lyrics_cache ORDER BY updated_at DESC LIMIT -1 OFFSET ?1
                 )",
            )?;
            evict.execute(params![MAX_CACHED_LYRICS_ROWS as i64])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_lyrics_async(&self, track_id: SharedString, lyrics: Arc<TrackLyrics>) {
        let cache = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = cache.save_lyrics(&track_id, &lyrics) {
                warn!("failed to cache lyrics for '{track_id}': {err:#}");
            }
        });
    }

    pub fn clear_user_library(&self) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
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
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(64); PRAGMA shrink_memory;");
        Ok(())
    }

    pub fn flush_and_checkpoint(&self) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute_batch(
                "PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize; PRAGMA shrink_memory;",
            );
        }
    }
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn unix_day(ts: SystemTime) -> i64 {
    ts.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        / 86_400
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

fn parse_cache_filename(name: &str) -> Option<(u64, u32)> {
    let stem = name.strip_suffix(".jpg")?;
    let (hex_part, bucket_part) = stem.split_once('_')?;
    let hash = u64::from_str_radix(hex_part, 16).ok()?;
    let bucket = bucket_part.parse::<u32>().ok()?;
    Some((hash, bucket))
}

struct InFlightGuard {
    key: (u64, u32),
    set: Arc<Mutex<HashSet<(u64, u32)>>>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.key);
        }
    }
}

struct PruneGuard<'a>(&'a AtomicBool);

impl Drop for PruneGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct ArtworkCacheInner {
    dir: PathBuf,
    client: OnceLock<reqwest::Client>,
    semaphore: Arc<Semaphore>,
    in_flight: Arc<Mutex<HashSet<(u64, u32)>>>,
    disk_index: RwLock<HashMap<(u64, u32), i64>>,
    index_ready: AtomicBool,
    saves_since_prune: AtomicUsize,
    pruning: AtomicBool,
}

pub type ArtworkReadyHook = (SharedString, mpsc::UnboundedSender<(SharedString, Arc<Path>)>);

#[derive(Clone)]
pub struct ArtworkCache(Arc<ArtworkCacheInner>);

impl ArtworkCache {
    pub fn open_default() -> Result<Self> {
        Self::new(app_cache_dir().join("artwork"))
    }

    pub fn new(dir: PathBuf) -> Result<Self> {
        ensure_private_dir(&dir)
            .with_context(|| format!("create artwork dir {}", dir.display()))?;
        Ok(Self(Arc::new(ArtworkCacheInner {
            dir,
            client: OnceLock::new(),
            semaphore: Arc::new(Semaphore::new(8)),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            disk_index: RwLock::new(HashMap::new()),
            index_ready: AtomicBool::new(false),
            saves_since_prune: AtomicUsize::new(0),
            pruning: AtomicBool::new(false),
        })))
    }

    pub fn http_client(&self) -> Result<&reqwest::Client> {
        if let Some(c) = self.0.client.get() {
            return Ok(c);
        }
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(2)
            .pool_idle_timeout(Duration::from_secs(30))
            .http2_adaptive_window(true)
            .tcp_keepalive(Duration::from_secs(60))
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36")
            .build()?;
        let _ = self.0.client.set(client);
        Ok(self.0.client.get().expect("client initialized"))
    }

#[cfg(test)]
    pub fn path_for_key(&self, cache_key: &str) -> PathBuf {
        self.0.dir.join(format!("{cache_key}.jpg"))
    }

    pub fn path_for_pair(&self, hash: u64, bucket: u32) -> PathBuf {
        self.0.dir.join(format!("{hash:016x}_{bucket}.jpg"))
    }

    pub fn warm_index_async(&self) {
        let cache = self.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(entries) = fs::read_dir(&cache.0.dir) else {
                return;
            };
            let mut map = HashMap::new();
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() || meta.len() == 0 {
                    continue;
                }
                let fname = entry.file_name();
                let Some(s) = fname.to_str() else { continue };
                if let Some(pair) = parse_cache_filename(s) {
                    let day = meta.modified().map(unix_day).unwrap_or(0);
                    map.insert(pair, day);
                }
            }
            if let Ok(mut guard) = cache.0.disk_index.write() {
                for (k, v) in map {
                    guard.entry(k).or_insert(v);
                }
                cache.0.index_ready.store(true, Ordering::Release);
            }
        });
    }

    fn touch_mtime_async(&self, pair: (u64, u32), path: PathBuf, today_day: i64) {
        if let Ok(mut guard) = self.0.disk_index.write() {
            guard.insert(pair, today_day);
        }
        tokio::task::spawn_blocking(move || {
            if let Ok(f) = fs::OpenOptions::new().write(true).open(&path) {
                let _ = f.set_modified(SystemTime::now());
            }
        });
    }

    fn lookup_by_pair(&self, hash: u64, bucket: u32) -> Option<Arc<Path>> {
        let pair = (hash, bucket);
        let today_day = unix_day(SystemTime::now());

        if let Ok(guard) = self.0.disk_index.read() {
            if let Some(&touched_day) = guard.get(&pair) {
                let path: Arc<Path> = Arc::from(self.path_for_pair(hash, bucket));
                if today_day - touched_day >= ARTWORK_MTIME_TOUCH_AGE_DAYS
                    && tokio::runtime::Handle::try_current().is_ok()
                {
                    drop(guard);
                    self.touch_mtime_async(pair, path.to_path_buf(), today_day);
                }
                return Some(path);
            }
            if self.0.index_ready.load(Ordering::Acquire) {
                return None;
            }
        }

        // Fallback before initial directory scan finishes (or in standalone sync tests).
        let path = self.path_for_pair(hash, bucket);
        let meta = fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() == 0 {
            return None;
        }
        let mtime_day = meta.modified().map(unix_day).unwrap_or(0);
        if let Ok(mut guard) = self.0.disk_index.write() {
            guard.insert(pair, mtime_day);
        }
        if today_day - mtime_day >= ARTWORK_MTIME_TOUCH_AGE_DAYS
            && let Ok(f) = fs::OpenOptions::new().write(true).open(&path)
        {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(Arc::from(path))
    }

    pub fn lookup_existing(&self, template_url: &str, size: u32) -> Option<Arc<Path>> {
        let trimmed = template_url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let bucket = effective_artwork_bucket(trimmed, size);
        let hash = artwork_cache_key_u64(trimmed, bucket);
        self.lookup_by_pair(hash, bucket)
    }

    pub fn prune(&self, max_bytes: u64, max_files: usize) -> Result<usize> {
        if self
            .0
            .pruning
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Ok(0);
        }
        let _prune_guard = PruneGuard(&self.0.pruning);

        let mut jpgs: Vec<(OsString, u64, SystemTime)> = Vec::new();
        let mut total_bytes: u64 = 0;

        for entry in fs::read_dir(&self.0.dir)? {
            let Ok(entry) = entry else { continue };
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
                    let _ = fs::remove_file(self.0.dir.join(&name));
                }
                continue;
            }
            let len = meta.len();
            if len == 0 {
                let _ = fs::remove_file(self.0.dir.join(&name));
                continue;
            }
            total_bytes = total_bytes.saturating_add(len);
            let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
            jpgs.push((name, len, mtime));
        }

        if total_bytes <= max_bytes && jpgs.len() <= max_files {
            return Ok(0);
        }

        let target_bytes = max_bytes.saturating_mul(8) / 10;
        let target_files = max_files.saturating_mul(8) / 10;
        jpgs.sort_unstable_by_key(|(_, _, mtime)| *mtime);

        let mut remaining_files = jpgs.len();
        let mut removed_pairs = Vec::new();
        let mut removed = 0;
        for (name, len, _) in jpgs {
            if total_bytes <= target_bytes && remaining_files <= target_files {
                break;
            }
            let path = self.0.dir.join(&name);
            if fs::remove_file(&path).is_ok() {
                total_bytes = total_bytes.saturating_sub(len);
                remaining_files = remaining_files.saturating_sub(1);
                removed += 1;
                if let Some(s) = name.to_str()
                    && let Some(pair) = parse_cache_filename(s)
                {
                    removed_pairs.push(pair);
                }
            }
        }
        if !removed_pairs.is_empty()
            && let Ok(mut guard) = self.0.disk_index.write()
        {
            for pair in removed_pairs {
                guard.remove(&pair);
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
        template_url: &str,
        size: u32,
        event_tx: async_channel::Sender<BackendEvent>,
    ) {
        self.request_download_with_hook(template_url, size, event_tx, None);
    }

    pub fn request_download_with_hook(
        &self,
        template_url: &str,
        size: u32,
        event_tx: async_channel::Sender<BackendEvent>,
        on_ready_hook: Option<ArtworkReadyHook>,
    ) {
        let trimmed = template_url.trim();
        let bucket = effective_artwork_bucket(trimmed, size);
        let hash = artwork_cache_key_u64(trimmed, bucket);
        let resolved = artwork_url_for_size(trimmed, if bucket == 0 { size } else { bucket });
        if resolved.is_empty()
            || (!resolved.starts_with("http://") && !resolved.starts_with("https://"))
        {
            let _ = event_tx.try_send(BackendEvent::ArtworkFailed { hash, size: bucket });
            return;
        }

        if let Some(existing_path) = self.lookup_by_pair(hash, bucket) {
            if let Some((play_id, hook_tx)) = on_ready_hook {
                let _ = hook_tx.send((play_id, Arc::clone(&existing_path)));
            }
            let _ = event_tx.try_send(BackendEvent::ArtworkReady {
                hash,
                size: bucket,
                path: existing_path,
            });
            return;
        }

        let pair = (hash, bucket);
        {
            let Ok(mut guard) = self.0.in_flight.lock() else {
                return;
            };
            if !guard.insert(pair) {
                return;
            }
        }

        let client = match self.http_client() {
            Ok(c) => c.clone(),
            Err(_) => {
                if let Ok(mut guard) = self.0.in_flight.lock() {
                    guard.remove(&pair);
                }
                let _ = event_tx.try_send(BackendEvent::ArtworkFailed { hash, size: bucket });
                return;
            }
        };
        let target_path = self.path_for_pair(hash, bucket);
        let cache = self.clone();

        tokio::spawn(async move {
            let _guard = InFlightGuard {
                key: pair,
                set: Arc::clone(&cache.0.in_flight),
            };

            let Ok(_permit) = cache.0.semaphore.acquire().await else {
                let _ = event_tx
                    .send(BackendEvent::ArtworkFailed { hash, size: bucket })
                    .await;
                return;
            };

            let result = fetch_and_save(&client, &resolved, &target_path, bucket).await;
            match result {
                Ok(true) => {
                    if let Ok(mut guard) = cache.0.disk_index.write() {
                        guard.insert(pair, unix_day(SystemTime::now()));
                    }
                    let path_arc: Arc<Path> = Arc::from(target_path);
                    if let Some((play_id, hook_tx)) = on_ready_hook {
                        let _ = hook_tx.send((play_id, Arc::clone(&path_arc)));
                    }
                    let _ = event_tx
                        .send(BackendEvent::ArtworkReady {
                            hash,
                            size: bucket,
                            path: path_arc,
                        })
                        .await;
                    let count = cache.0.saves_since_prune.fetch_add(1, Ordering::Relaxed) + 1;
                    if count.is_multiple_of(PRUNE_EVERY_SAVES) {
                        cache.prune_default_async();
                    }
                }
                Ok(false) => {
                    let _ = event_tx
                        .send(BackendEvent::ArtworkFailed { hash, size: bucket })
                        .await;
                }
                Err(err) => {
                    warn!("artwork fetch failed for {}: {err:#}", resolved);
                    let _ = event_tx
                        .send(BackendEvent::ArtworkFailed { hash, size: bucket })
                        .await;
                }
            }
        });
    }
}

async fn fetch_and_save(
    client: &reqwest::Client,
    url: &str,
    target: &Path,
    bucket: u32,
) -> Result<bool> {
    let mut resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Ok(false);
    }
    if let Some(len) = resp.content_length()
        && len as usize > MAX_ARTWORK_BYTES
    {
        return Ok(false);
    }

    let initial_cap = resp
        .content_length()
        .map(|n| (n as usize).min(MAX_ARTWORK_BYTES))
        .unwrap_or(16 * 1024);
    let mut bytes = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > MAX_ARTWORK_BYTES {
            return Ok(false);
        }
        bytes.extend_from_slice(&chunk);
    }

    if bytes.is_empty() || !is_valid_image_bytes(&bytes) {
        return Ok(false);
    }

    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = target.with_extension(format!("jpg.{pid}.{seq}.tmp"));
    let target_buf = target.to_path_buf();
    let max_dim = if bucket == 0 {
        MAX_NON_TEMPLATED_ARTWORK_DIM
    } else {
        bucket.max(MAX_NON_TEMPLATED_ARTWORK_DIM)
    };

    tokio::task::spawn_blocking(move || -> Result<()> {
        let output_bytes = maybe_downscale_artwork(&bytes, max_dim, bucket == 0);
        let to_write = output_bytes.as_deref().unwrap_or(&bytes);

        let res = (|| -> Result<()> {
            let mut f = File::create(&tmp_path)?;
            f.write_all(to_write)?;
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

/// Downscale oversized fixed artwork (e.g., 1200x1200 signed playlist covers -> 320x320 JPEG)
/// so neither disk cache nor decoded GPU/CPU BGRA buffers balloon unnecessarily.
pub fn maybe_downscale_artwork(bytes: &[u8], max_dim: u32, force_check: bool) -> Option<Vec<u8>> {
    if !force_check && bytes.len() <= 48 * 1024 {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    let w = img.width();
    let h = img.height();
    if w <= max_dim && h <= max_dim {
        return None;
    }
    let resized = img.resize(max_dim, max_dim, FilterType::Triangle);
    let rgb = resized.to_rgb8();
    let mut encoded = Vec::with_capacity(24 * 1024);
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, 88);
    enc.encode(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    if encoded.is_empty() {
        None
    } else {
        Some(encoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Album, NewReleasesFeed, Track, artwork_cache_key};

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
            }]
            .into(),
            ..Default::default()
        };

        cache.save_json(keys::LIBRARY_SONGS, &songs).unwrap();
        cache
            .save_json(keys::NEW_RELEASES_FEED, &new_releases)
            .unwrap();
        cache.save_json(keys::CHARTS_FEED, &songs).unwrap();
        cache
            .set_meta_batch(&[
                (keys::META_VOLUME, "0.65"),
                (keys::META_WAS_AUTHORIZED, "true"),
            ])
            .unwrap();

        let loaded: Vec<Track> = cache.load_json(keys::LIBRARY_SONGS).unwrap().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "Veridis Quo");
        let loaded_nr: NewReleasesFeed = cache.load_json(keys::NEW_RELEASES_FEED).unwrap().unwrap();
        assert_eq!(loaded_nr, new_releases);
        assert_eq!(
            cache.get_meta(keys::META_VOLUME).unwrap().as_deref(),
            Some("0.65")
        );
        assert!(cache.load_blob_age_secs(keys::LIBRARY_SONGS).unwrap() <= 5);

        // Save identical value again -> should cleanly succeed with no error.
        cache.save_json(keys::LIBRARY_SONGS, &songs).unwrap();

        cache.clear_user_library().unwrap();
        let cleared: Option<Vec<Track>> = cache.load_json(keys::LIBRARY_SONGS).unwrap();
        assert!(cleared.is_none());
        let cleared_nr: Option<NewReleasesFeed> =
            cache.load_json(keys::NEW_RELEASES_FEED).unwrap();
        assert!(cleared_nr.is_none());
        // Charts and user volume preference remain intact across sign-out.
        let charts_still: Option<Vec<Track>> = cache.load_json(keys::CHARTS_FEED).unwrap();
        assert!(charts_still.is_some());
        assert_eq!(
            cache.get_meta(keys::META_VOLUME).unwrap().as_deref(),
            Some("0.65")
        );

        cache.flush_and_checkpoint();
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

        // Fixed URLs deduplicate across all requested sizes into bucket _0.
        let fixed = "https://is1-ssl.mzstatic.com/image/thumb/gen/1200x1200AM.jpg";
        let fkey = artwork_cache_key(fixed, 300);
        let fpath = art.path_for_key(&fkey);
        fs::write(&fpath, b"fakefixed").unwrap();
        assert_eq!(art.lookup_existing(fixed, 96).as_deref(), Some(fpath.as_path()));
        assert_eq!(art.lookup_existing(fixed, 300).as_deref(), Some(fpath.as_path()));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_maybe_downscale_artwork() {
        use image::{DynamicImage, RgbImage};
        let big = DynamicImage::ImageRgb8(RgbImage::new(800, 800));
        let mut big_jpg = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut big_jpg, 85);
        enc.encode(
            big.to_rgb8().as_raw(),
            800,
            800,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();

        let resized_bytes = maybe_downscale_artwork(&big_jpg, 320, true).unwrap();
        let decoded = image::load_from_memory(&resized_bytes).unwrap();
        assert_eq!(decoded.width(), 320);
        assert_eq!(decoded.height(), 320);

        let small = DynamicImage::ImageRgb8(RgbImage::new(200, 200));
        let mut small_jpg = Vec::new();
        let mut enc2 = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut small_jpg, 85);
        enc2.encode(
            small.to_rgb8().as_raw(),
            200,
            200,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
        assert!(maybe_downscale_artwork(&small_jpg, 320, true).is_none());
    }

    #[test]
    fn test_jwt_has_remaining_ttl() {
        fn b64url(s: &[u8]) -> String {
            const TBL: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut out = String::new();
            let mut i = 0;
            while i < s.len() {
                let b0 = s[i] as u32;
                let b1 = if i + 1 < s.len() { s[i + 1] as u32 } else { 0 };
                let b2 = if i + 2 < s.len() { s[i + 2] as u32 } else { 0 };
                let triple = (b0 << 16) | (b1 << 8) | b2;
                out.push(TBL[((triple >> 18) & 63) as usize] as char);
                out.push(TBL[((triple >> 12) & 63) as usize] as char);
                if i + 1 < s.len() {
                    out.push(TBL[((triple >> 6) & 63) as usize] as char);
                }
                if i + 2 < s.len() {
                    out.push(TBL[(triple & 63) as usize] as char);
                }
                i += 3;
            }
            out
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let make_jwt = |exp: u64| {
            format!(
                "{}.{}.sig",
                b64url(br#"{"alg":"ES256"}"#),
                b64url(format!(r#"{{"exp":{exp}}}"#).as_bytes())
            )
        };
        assert!(jwt_has_remaining_ttl(&make_jwt(now + 7200), 3600));
        assert!(!jwt_has_remaining_ttl(&make_jwt(now + 100), 3600));
        assert!(!jwt_has_remaining_ttl(&make_jwt(now.saturating_sub(10)), 0));
        assert!(!jwt_has_remaining_ttl("not.a.jwt", 0));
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
        let k1 = (11u64, 300u32);
        {
            set.lock().unwrap().insert(k1);
            let _guard = InFlightGuard {
                key: k1,
                set: Arc::clone(&set),
            };
            assert!(set.lock().unwrap().contains(&k1));
        }
        assert!(!set.lock().unwrap().contains(&k1));

        let k2 = (22u64, 0u32);
        set.lock().unwrap().insert(k2);
        let set_panic = Arc::clone(&set);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = InFlightGuard {
                key: k2,
                set: set_panic,
            };
            panic!("boom");
        }));
        assert!(res.is_err());
        assert!(!set.lock().unwrap().contains(&k2));
    }
}
