use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use tokio::sync::Semaphore;
use tracing::{debug, warn};

use crate::model::{BackendEvent, artwork_cache_key, artwork_url_for_size};

pub fn app_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("apple-music-gpui")
}

pub fn app_cache_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("."))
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
        fs::create_dir_all(parent)
            .with_context(|| format!("create auth dir {}", parent.display()))?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(session)?;
    fs::write(&tmp_path, &data)?;
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
    fs::rename(&tmp_path, path)?;
    Ok(())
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
    pub const META_STOREFRONT: &str = "storefront";
    pub const META_WAS_AUTHORIZED: &str = "was_authorized";
}

#[derive(Clone)]
pub struct LibraryCache {
    conn: Arc<Mutex<Connection>>,
}

impl LibraryCache {
    pub fn open() -> Result<Self> {
        let dir = app_cache_dir();
        fs::create_dir_all(&dir).with_context(|| format!("create cache dir {}", dir.display()))?;
        Self::open_at(&dir.join("library.db"))
    }

    pub fn open_at(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("open sqlite db {}", db_path.display()))?;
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

    pub fn save_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        conn.execute(
            "INSERT INTO cache_blobs (key, json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            params![key, json, now],
        )?;
        Ok(())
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

    pub fn clear_user_library(&self) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        conn.execute(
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
        conn.execute("DELETE FROM kv_meta WHERE key = ?1", params![keys::META_WAS_AUTHORIZED])?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct ArtworkCache {
    dir: PathBuf,
    client: reqwest::Client,
    semaphore: Arc<Semaphore>,
    in_flight: Arc<Mutex<HashSet<String>>>,
}

impl ArtworkCache {
    pub fn open_default() -> Result<Self> {
        Self::new(app_cache_dir().join("artwork"))
    }

    pub fn new(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir)
            .with_context(|| format!("create artwork dir {}", dir.display()))?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36")
            .build()?;
        Ok(Self {
            dir,
            client,
            semaphore: Arc::new(Semaphore::new(8)),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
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
        if path.is_file() { Some(path) } else { None }
    }

    pub fn request_download(
        &self,
        template_url: String,
        size: u32,
        event_tx: async_channel::Sender<BackendEvent>,
    ) {
        let resolved = artwork_url_for_size(&template_url, size);
        if resolved.is_empty() || (!resolved.starts_with("http://") && !resolved.starts_with("https://")) {
            return;
        }

        let cache_key = artwork_cache_key(&template_url, size);
        let target_path = self.path_for_key(&cache_key);
        if target_path.is_file() {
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

        tokio::spawn(async move {
            let _permit = match semaphore.acquire_owned().await {
                Ok(p) => p,
                Err(_) => {
                    if let Ok(mut g) = in_flight.lock() {
                        g.remove(&cache_key);
                    }
                    return;
                }
            };

            let result = fetch_and_save(&client, &resolved, &target_path).await;
            if let Ok(mut g) = in_flight.lock() {
                g.remove(&cache_key);
            }

            match result {
                Ok(true) => {
                    debug!("cached artwork {}", cache_key);
                    let _ = event_tx
                        .send(BackendEvent::ArtworkReady {
                            cache_key,
                            path: target_path,
                        })
                        .await;
                }
                Ok(false) => {}
                Err(err) => {
                    warn!("artwork fetch failed for {}: {err:#}", resolved);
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
    let bytes = resp.bytes().await?;
    if bytes.is_empty() {
        return Ok(false);
    }

    let tmp_path = target.with_extension("jpg.tmp");
    let target_buf = target.to_path_buf();
    let data = bytes.to_vec();
    tokio::task::spawn_blocking(move || -> Result<()> {
        fs::write(&tmp_path, &data)?;
        fs::rename(&tmp_path, &target_buf)?;
        Ok(())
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
}
