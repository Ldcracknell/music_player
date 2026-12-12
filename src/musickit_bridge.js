(() => {
  if (window.__gpuiAmInstalled) return;
  window.__gpuiAmInstalled = true;

  try {
    if (!document.getElementById('__gpui_no_anim')) {
      const style = document.createElement('style');
      style.id = '__gpui_no_anim';
      style.textContent = '*{animation:none!important;transition:none!important;}';
      (document.head || document.documentElement)?.appendChild(style);
    }
  } catch (_) {}

  const emit = (obj) => {
    try {
      if (typeof window.__gpuiBridge === 'function') {
        window.__gpuiBridge(JSON.stringify(obj));
      }
    } catch (_) {}
  };

  const extractErrorMessage = (err) => {
    if (!err) return 'Playback error';
    if (typeof err === 'string') return err;
    if (err.errorMessage) return String(err.errorMessage);
    if (err.message) return String(err.message);
    if (err.description) return String(err.description);
    if (err.errorCode) return `Playback error (${err.errorCode})`;
    try {
      return JSON.stringify(err);
    } catch (_) {
      return String(err);
    }
  };

  const getMk = () => {
    try {
      return window.MusicKit ? window.MusicKit.getInstance() : null;
    } catch (_) {
      return null;
    }
  };

  const getStorefront = (mk) => {
    if (!mk) return 'us';
    if (mk.isAuthorized && mk.storefrontCountryCode) {
      return String(mk.storefrontCountryCode);
    }
    return mk.storefrontId ? String(mk.storefrontId) : 'us';
  };

  const extractArtworkUrl = (art) => {
    if (!art) return null;
    if (typeof art === 'string') return art;
    if (typeof art.url === 'string' && art.url.length > 0) return art.url;
    return null;
  };

  const extractYear = (releaseDate) => {
    if (!releaseDate) return null;
    const s = String(releaseDate);
    return s.length >= 4 ? s.slice(0, 4) : s;
  };

  const serializeTrack = (item) => {
    if (!item) return null;
    const attrs = item.attributes || {};
    const playParams = attrs.playParams || item.playParams || {};
    const id = String(item.id || playParams.id || '');
    const catRelId = item.relationships?.catalog?.data?.[0]?.id || null;
    const catalogId = playParams.catalogId
      ? String(playParams.catalogId)
      : catRelId
        ? String(catRelId)
        : (item.type === 'songs' || playParams.kind === 'song') && !id.startsWith('i.')
          ? id
          : null;
    const playId = String(playParams.id || catalogId || id);
    const isLibrary =
      String(item.type || '').startsWith('library') ||
      Boolean(playParams.isLibrary) ||
      id.startsWith('i.');

    let durationMs = 0;
    if (typeof attrs.durationInMillis === 'number') {
      durationMs = Math.max(0, Math.round(attrs.durationInMillis));
    } else if (typeof item.playbackDuration === 'number') {
      durationMs =
        item.playbackDuration > 20000
          ? Math.round(item.playbackDuration)
          : Math.round(item.playbackDuration * 1000);
    }

    let urlAlbumId = null;
    if (typeof attrs.url === 'string') {
      const m = attrs.url.match(/\/album\/[^/]+\/(\d+)/);
      if (m) urlAlbumId = m[1];
    }

    const albumId =
      item.relationships?.albums?.data?.[0]?.id ||
      attrs.albumId ||
      urlAlbumId ||
      null;
    const artistId =
      item.relationships?.artists?.data?.[0]?.id ||
      attrs.artistId ||
      null;

    return {
      id,
      catalog_id: catalogId,
      play_id: playId,
      title: String(attrs.name || item.title || 'Unknown Track'),
      artist: String(attrs.artistName || item.artistName || 'Unknown Artist'),
      album: String(attrs.albumName || item.albumName || item.albumInfo || ''),
      album_id: albumId ? String(albumId) : null,
      artist_id: artistId ? String(artistId) : null,
      duration_ms: durationMs,
      artwork_url: extractArtworkUrl(attrs.artwork || item.artwork || (item.artworkURL ? { url: item.artworkURL } : null)),
      explicit: attrs.contentRating === 'explicit',
      track_number: Number(attrs.trackNumber || item.trackNumber || 0),
      is_library: isLibrary,
    };
  };

  const serializeAlbum = (item) => {
    if (!item) return null;
    const attrs = item.attributes || {};
    const id = String(item.id || '');
    const isLibrary = String(item.type || '').startsWith('library') || id.startsWith('l.');
    const catId =
      item.relationships?.catalog?.data?.[0]?.id ||
      attrs.playParams?.catalogId ||
      (!isLibrary && id ? id : null);
    const artistId =
      item.relationships?.artists?.data?.[0]?.id ||
      attrs.artistId ||
      null;
    return {
      id,
      catalog_id: catId ? String(catId) : null,
      name: String(attrs.name || 'Untitled Album'),
      artist: String(attrs.artistName || ''),
      artist_id: artistId ? String(artistId) : null,
      artwork_url: extractArtworkUrl(attrs.artwork),
      release_year: extractYear(attrs.releaseDate),
      release_date: attrs.releaseDate ? String(attrs.releaseDate) : null,
      is_single: Boolean(attrs.isSingle),
      track_count: Number(attrs.trackCount || 0),
      genre: Array.isArray(attrs.genreNames) && attrs.genreNames.length > 0 ? String(attrs.genreNames[0]) : null,
      is_library: isLibrary,
      editorial_notes: attrs.editorialNotes?.short || attrs.editorialNotes?.standard || null,
    };
  };

  const serializeArtist = (item) => {
    if (!item) return null;
    const attrs = item.attributes || {};
    const id = String(item.id || '');
    const isLibrary = String(item.type || '').startsWith('library') || id.startsWith('r.');
    const catItem = item.relationships?.catalog?.data?.[0] || null;
    const catId = catItem?.id || (!isLibrary && id ? id : null);
    return {
      id,
      catalog_id: catId ? String(catId) : null,
      name: String(attrs.name || 'Unknown Artist'),
      artwork_url:
        extractArtworkUrl(attrs.artwork) ||
        extractArtworkUrl(catItem?.attributes?.artwork),
      is_library: isLibrary,
    };
  };

  const serializePlaylist = (item) => {
    if (!item) return null;
    const attrs = item.attributes || {};
    const id = String(item.id || '');
    const isLibrary = String(item.type || '').startsWith('library') || id.startsWith('p.');
    return {
      id,
      name: String(attrs.name || 'Untitled Playlist'),
      curator: attrs.curatorName ? String(attrs.curatorName) : null,
      description: attrs.description?.short || attrs.description?.standard || null,
      artwork_url: extractArtworkUrl(attrs.artwork),
      is_library: isLibrary,
    };
  };

  const stateNameFromCode = (code) => {
    switch (Number(code)) {
      case 1: return 'loading';
      case 2: return 'playing';
      case 3: return 'paused';
      case 4: return 'stopped';
      case 5: return 'ended';
      case 6: return 'seeking';
      case 8: return 'waiting';
      case 9: return 'stalled';
      case 10: return 'completed';
      default: return 'none';
    }
  };

  const getQueueItems = (mk) => {
    try {
      const items = mk?.queue?.items || mk?._queue?.items || [];
      return Array.isArray(items) ? items.map(serializeTrack).filter(Boolean) : [];
    } catch (_) {
      return [];
    }
  };

  const getSnapshot = () => {
    const mk = getMk();
    if (!mk) {
      return {
        is_authorized: false,
        storefront_id: 'us',
        storefront_country_code: null,
        preview_only: true,
        snapshot: null,
      };
    }
    const queue = getQueueItems(mk);
    const pos = Number(mk.queue?.position ?? mk._queue?.position ?? 0);
    const nowPlaying = serializeTrack(mk.nowPlayingItem) || queue[pos] || null;
    const dur = Number(mk.currentPlaybackDuration || 0);
    const cur = Number(mk.currentPlaybackTime || 0);
    return {
      is_authorized: Boolean(mk.isAuthorized),
      storefront_id: getStorefront(mk),
      storefront_country_code: mk.storefrontCountryCode ? String(mk.storefrontCountryCode) : null,
      preview_only: Boolean(mk.previewOnly),
      snapshot: {
        state: stateNameFromCode(mk.playbackState),
        now_playing: nowPlaying,
        current_time_secs: Number.isFinite(cur) ? cur : 0,
        duration_secs: Number.isFinite(dur) && dur > 0 ? dur : (nowPlaying ? nowPlaying.duration_ms / 1000 : 0),
        volume: Number.isFinite(Number(mk.volume)) ? Number(mk.volume) : 0.75,
        shuffle: Number(mk.shuffleMode) === 1 ? 'songs' : 'off',
        repeat: Number(mk.repeatMode) === 1 ? 'one' : Number(mk.repeatMode) === 2 ? 'all' : 'none',
        queue,
        queue_position: Math.max(0, pos),
      },
    };
  };

  let lastTimeEmitMs = 0;
  let snapshotQueued = false;
  const bindEvents = () => {
    const mk = getMk();
    const events = window.MusicKit?.Events;
    if (!mk || !events || mk.__gpuiEventsBound) return;
    mk.__gpuiEventsBound = true;

    const scheduleEmitSnapshot = () => {
      if (snapshotQueued) return;
      snapshotQueued = true;
      queueMicrotask(() => {
        snapshotQueued = false;
        const s = getSnapshot();
        if (s.snapshot) {
          emit({ type: 'snapshot', snapshot: s.snapshot });
        }
      });
    };

    for (const evName of [
      events.playbackStateDidChange,
      events.nowPlayingItemDidChange,
      events.queueItemsDidChange,
      events.queuePositionDidChange,
      events.shuffleModeDidChange,
      events.repeatModeDidChange,
    ]) {
      if (evName) mk.addEventListener(evName, scheduleEmitSnapshot);
    }

    if (events.playbackVolumeDidChange) {
      mk.addEventListener(events.playbackVolumeDidChange, () => {
        const v = Number(mk.volume);
        if (Number.isFinite(v)) {
          emit({ type: 'volume', volume: Math.max(0, Math.min(1, v)) });
        }
      });
    }

    if (events.playbackTimeDidChange) {
      mk.addEventListener(events.playbackTimeDidChange, () => {
        const now = performance.now();
        if (now - lastTimeEmitMs < 240) return;
        lastTimeEmitMs = now;
        const cur = Number(mk.currentPlaybackTime || 0);
        const dur = Number(mk.currentPlaybackDuration || 0);
        emit({
          type: 'time',
          current_time_secs: Number.isFinite(cur) ? cur : 0,
          duration_secs: Number.isFinite(dur) ? dur : 0,
          seeked: false,
        });
      });
    }

    if (events.playbackDurationDidChange) {
      mk.addEventListener(events.playbackDurationDidChange, () => {
        const cur = Number(mk.currentPlaybackTime || 0);
        const dur = Number(mk.currentPlaybackDuration || 0);
        emit({
          type: 'time',
          current_time_secs: Number.isFinite(cur) ? cur : 0,
          duration_secs: Number.isFinite(dur) ? dur : 0,
          seeked: false,
        });
      });
    }

    for (const authEv of [
      events.authorizationStatusDidChange,
      events.userTokenDidChange,
      events.authReflectionDidComplete,
    ]) {
      if (authEv) {
        mk.addEventListener(authEv, () => {
          cachedRecsData = null;
          cachedRecsAt = 0;
          emit({
            type: 'auth',
            is_authorized: Boolean(mk.isAuthorized),
            storefront_id: getStorefront(mk),
            preview_only: Boolean(mk.previewOnly),
          });
        });
      }
    }

    if (events.mediaPlaybackError) {
      mk.addEventListener(events.mediaPlaybackError, (err) => {
        emit({ type: 'error', message: extractErrorMessage(err) });
      });
    }

    if (events.drmUnsupported) {
      mk.addEventListener(events.drmUnsupported, () => {
        emit({ type: 'error', message: 'Widevine DRM unsupported in browser engine' });
      });
    }
  };

  bindEvents();

  const apiGet = async (path, query = {}) => {
    const mk = getMk();
    if (!mk) throw new Error('MusicKit not ready');
    return await mk.api.music(path, query);
  };

  let cachedRecsData = null;
  let cachedRecsAt = 0;
  let cachedRecsInFlight = null;

  const getRecommendations = async (force = false) => {
    const now = Date.now();
    if (!force && cachedRecsData && now - cachedRecsAt < 30000) {
      return cachedRecsData;
    }
    if (!force && cachedRecsInFlight) {
      return await cachedRecsInFlight;
    }
    cachedRecsInFlight = (async () => {
      try {
        const res = await apiGet('/v1/me/recommendations', { limit: 30 });
        const data = res?.data?.data || [];
        cachedRecsData = data;
        cachedRecsAt = Date.now();
        return data;
      } finally {
        cachedRecsInFlight = null;
      }
    })();
    return await cachedRecsInFlight;
  };

  const paginateLibrary = async (path, mapper, maxItems = 5000, extraQuery = {}) => {
    const mk = getMk();
    if (!mk || !mk.isAuthorized) return [];
    const limit = 100;

    let firstRes;
    try {
      firstRes = await mk.api.music(path, { ...extraQuery, limit, offset: 0 });
    } catch (err) {
      if (Object.keys(extraQuery).length > 0) {
        firstRes = await mk.api.music(path, { limit, offset: 0 });
        extraQuery = {};
      } else {
        throw err;
      }
    }

    const firstItems = firstRes?.data?.data || [];
    if (!Array.isArray(firstItems) || firstItems.length === 0) return [];
    const results = firstItems.map(mapper).filter(Boolean);
    if (!firstRes?.data?.next || firstItems.length < limit || results.length >= maxItems) {
      return results.slice(0, maxItems);
    }

    const total = Number(firstRes?.data?.meta?.total || 0);
    if (total > limit) {
      const cappedTotal = Math.min(total, maxItems);
      const offsets = [];
      for (let off = firstItems.length; off < cappedTotal; off += limit) {
        offsets.push(off);
      }
      const CONCURRENCY = 3;
      for (let i = 0; i < offsets.length && results.length < maxItems; i += CONCURRENCY) {
        const batch = offsets.slice(i, i + CONCURRENCY);
        const pages = await Promise.all(
          batch.map((offset) => mk.api.music(path, { ...extraQuery, limit, offset }))
        );
        for (const page of pages) {
          for (const item of page?.data?.data || []) {
            const mapped = mapper(item);
            if (mapped) results.push(mapped);
          }
        }
      }
      return results.slice(0, maxItems);
    }

    let offset = firstItems.length;
    while (results.length < maxItems) {
      const res = await mk.api.music(path, { ...extraQuery, limit, offset });
      const items = res?.data?.data;
      if (!Array.isArray(items) || items.length === 0) break;
      for (const item of items) {
        const mapped = mapper(item);
        if (mapped) results.push(mapped);
      }
      if (!res?.data?.next || items.length < limit) break;
      offset += items.length;
    }
    return results.slice(0, maxItems);
  };

  const paginateRelNext = async (initialItems, initialNext, mapper, maxItems = 1000) => {
    const out = initialItems.map(mapper).filter(Boolean);
    let nextUrl = initialNext || null;
    while (nextUrl && out.length < maxItems) {
      try {
        const res = await apiGet(nextUrl);
        const items = res?.data?.data || [];
        if (!Array.isArray(items) || items.length === 0) break;
        for (const item of items) {
          const mapped = mapper(item);
          if (mapped) out.push(mapped);
        }
        nextUrl = res?.data?.next || null;
      } catch (_) {
        break;
      }
    }
    return out.slice(0, maxItems);
  };

  const checkWidevine = async () => {
    try {
      const access = await navigator.requestMediaKeySystemAccess('com.widevine.alpha', [
        {
          initDataTypes: ['cenc'],
          audioCapabilities: [{ contentType: 'audio/mp4;codecs="mp4a.40.2"' }],
        },
      ]);
      return { ok: true, key_system: access.keySystem };
    } catch (err) {
      return { ok: false, error: String(err) };
    }
  };

  window.__gpuiAm = {
    getSnapshot,
    checkWidevine,
    ensureBound: () => {
      bindEvents();
      return getSnapshot();
    },

    applySavedAuth(token, storefrontId) {
      const mk = getMk();
      if (token) {
        const exp = '; path=/; domain=.music.apple.com; max-age=15552000; secure';
        document.cookie = `media-user-token=${encodeURIComponent(token)}${exp}`;
        if (storefrontId) {
          document.cookie = `itua=${encodeURIComponent(storefrontId)}${exp}`;
        }
        if (mk) {
          try { mk.updateUserTokenFromStorage?.(); } catch (_) {}
          if (!mk.isAuthorized) {
            try { mk.musicUserToken = token; } catch (_) {}
            try { mk.updateUserTokenFromStorage?.(); } catch (_) {}
          }
        }
      }
      return getSnapshot();
    },

    async playTracks(playIds, startIndex = 0, shuffle = null) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      if (!Array.isArray(playIds) || playIds.length === 0) {
        return getSnapshot().snapshot;
      }
      if (shuffle !== null && shuffle !== undefined) {
        mk.shuffleMode = shuffle ? 1 : 0;
      }
      const clampedStart = Math.max(0, Math.min(Number(startIndex) || 0, playIds.length - 1));
      await mk.setQueue({
        songs: playIds,
        startWith: clampedStart,
        startPlaying: true,
      });
      if (![1, 2, 6, 8].includes(Number(mk.playbackState))) {
        try {
          await mk.play();
        } catch (err) {
          emit({ type: 'error', message: extractErrorMessage(err) });
          throw err;
        }
      }
      return getSnapshot().snapshot;
    },

    async playContainer(kind, id, shuffle = null) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      if (shuffle !== null && shuffle !== undefined) {
        mk.shuffleMode = shuffle ? 1 : 0;
      }
      await mk.setQueue({
        [kind]: id,
        startPlaying: true,
      });
      if (![1, 2, 6, 8].includes(Number(mk.playbackState))) {
        try {
          await mk.play();
        } catch (err) {
          emit({ type: 'error', message: extractErrorMessage(err) });
          throw err;
        }
      }
      return getSnapshot().snapshot;
    },

    async togglePlayPause() {
      const mk = getMk();
      if (!mk) return null;
      const st = Number(mk.playbackState);
      if (st === 2 || st === 1 || st === 8) {
        await mk.pause();
      } else {
        await mk.play();
      }
      return getSnapshot().snapshot;
    },

    async play() {
      const mk = getMk();
      if (!mk) return null;
      await mk.play();
      return getSnapshot().snapshot;
    },

    async pause() {
      const mk = getMk();
      if (!mk) return null;
      await mk.pause();
      return getSnapshot().snapshot;
    },

    async stop() {
      const mk = getMk();
      if (!mk) return null;
      if (typeof mk.stop === 'function') await mk.stop();
      else await mk.pause();
      return getSnapshot().snapshot;
    },

    async next() {
      const mk = getMk();
      if (!mk) return null;
      await mk.skipToNextItem();
      return getSnapshot().snapshot;
    },

    async previous() {
      const mk = getMk();
      if (!mk) return null;
      const pos = Number(mk.queue?.position ?? mk._queue?.position ?? 0);
      if (Number(mk.currentPlaybackTime || 0) > 3.0 || (pos <= 0 && Number(mk.repeatMode) !== 2)) {
        await mk.seekToTime(0);
        lastTimeEmitMs = 0;
        const dur = Number(mk.currentPlaybackDuration || 0);
        emit({ type: 'time', current_time_secs: 0, duration_secs: Number.isFinite(dur) ? dur : 0, seeked: true });
      } else {
        await mk.skipToPreviousItem();
      }
      return getSnapshot().snapshot;
    },

    async seek(secs) {
      const mk = getMk();
      if (!mk) return null;
      const dur = Number(mk.currentPlaybackDuration || 0);
      let target = Math.max(0, Number(secs) || 0);
      if (Number.isFinite(dur) && dur > 0) {
        target = Math.min(target, Math.max(0, dur - 0.1));
      }
      lastTimeEmitMs = 0;
      await mk.seekToTime(target);
      emit({
        type: 'time',
        current_time_secs: target,
        duration_secs: Number.isFinite(dur) ? dur : 0,
        seeked: true,
      });
      return getSnapshot().snapshot;
    },

    async setVolume(vol) {
      const mk = getMk();
      if (!mk) return null;
      const clamped = Math.max(0, Math.min(1, Number(vol) || 0));
      mk.volume = clamped;
      return { volume: Number.isFinite(Number(mk.volume)) ? Number(mk.volume) : clamped };
    },

    async toggleShuffle() {
      const mk = getMk();
      if (!mk) return null;
      mk.shuffleMode = Number(mk.shuffleMode) === 1 ? 0 : 1;
      return getSnapshot().snapshot;
    },

    async setShuffle(on) {
      const mk = getMk();
      if (!mk) return null;
      mk.shuffleMode = on ? 1 : 0;
      return getSnapshot().snapshot;
    },

    async cycleRepeat() {
      const mk = getMk();
      if (!mk) return null;
      const cur = Number(mk.repeatMode || 0);
      mk.repeatMode = cur === 0 ? 2 : cur === 2 ? 1 : 0;
      return getSnapshot().snapshot;
    },

    async setRepeat(modeStr) {
      const mk = getMk();
      if (!mk) return null;
      mk.repeatMode = modeStr === 'one' ? 1 : modeStr === 'all' ? 2 : 0;
      return getSnapshot().snapshot;
    },

    async playAt(index) {
      const mk = getMk();
      if (!mk) return null;
      if (typeof mk.playAt === 'function') {
        await mk.playAt(index);
      } else if (typeof mk.changeToMediaAtIndex === 'function') {
        await mk.changeToMediaAtIndex(index);
      }
      return getSnapshot().snapshot;
    },

    async playNext(playId) {
      const mk = getMk();
      if (!mk) return null;
      const items = mk?.queue?.items || mk?._queue?.items || [];
      if (!Array.isArray(items) || items.length === 0) {
        await mk.setQueue({ songs: [playId], startPlaying: true });
      } else {
        await mk.playNext({ song: playId });
      }
      return getSnapshot().snapshot;
    },

    async playLater(playId) {
      const mk = getMk();
      if (!mk) return null;
      const items = mk?.queue?.items || mk?._queue?.items || [];
      if (!Array.isArray(items) || items.length === 0) {
        await mk.setQueue({ songs: [playId], startPlaying: true });
      } else {
        await mk.playLater({ song: playId });
      }
      return getSnapshot().snapshot;
    },

    async removeFromQueue(index) {
      const mk = getMk();
      if (!mk) return null;
      const idx = Number(index);
      if (Number.isInteger(idx) && idx >= 0) {
        if (typeof mk.queue?.remove === 'function') {
          await mk.queue.remove(idx);
        } else {
          const items = getQueueItems(mk);
          if (idx < items.length) {
            const remaining = items.filter((_, i) => i !== idx).map((t) => t.play_id).filter(Boolean);
            const curPos = Number(mk.queue?.position ?? mk._queue?.position ?? 0);
            const nextPos = idx < curPos
              ? Math.max(0, curPos - 1)
              : Math.min(curPos, Math.max(0, remaining.length - 1));
            if (remaining.length === 0) {
              if (typeof mk.clearQueue === 'function') await mk.clearQueue();
              else if (typeof mk.stop === 'function') await mk.stop();
            } else {
              await mk.setQueue({
                songs: remaining,
                startWith: nextPos,
                startPlaying: Number(mk.playbackState) === 2,
              });
            }
          }
        }
      }
      return getSnapshot().snapshot;
    },

    async clearQueue() {
      const mk = getMk();
      if (!mk) return null;
      if (typeof mk.stop === 'function') {
        try { await mk.stop(); } catch (_) {}
      } else {
        try { await mk.pause(); } catch (_) {}
      }
      if (typeof mk.clearQueue === 'function') {
        await mk.clearQueue();
      } else {
        await mk.setQueue({ songs: [], startPlaying: false }).catch(() => {});
      }
      return getSnapshot().snapshot;
    },

    async search(term) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      const sf = getStorefront(mk);
      const res = await apiGet(`/v1/catalog/${sf}/search`, {
        term,
        types: ['songs', 'albums', 'artists', 'playlists'],
        limit: 25,
      });
      const r = res?.data?.results || {};
      return {
        query: term,
        songs: (r.songs?.data || []).map(serializeTrack).filter(Boolean),
        albums: (r.albums?.data || []).map(serializeAlbum).filter(Boolean),
        artists: (r.artists?.data || []).map(serializeArtist).filter(Boolean),
        playlists: (r.playlists?.data || []).map(serializePlaylist).filter(Boolean),
      };
    },

    async fetchCharts() {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      const sf = getStorefront(mk);
      const res = await apiGet(`/v1/catalog/${sf}/charts`, {
        types: ['songs', 'albums', 'playlists'],
        limit: 25,
      });
      const r = res?.data?.results || {};
      return {
        songs: (r.songs?.[0]?.data || []).map(serializeTrack).filter(Boolean),
        albums: (r.albums?.[0]?.data || []).map(serializeAlbum).filter(Boolean),
        playlists: (r.playlists?.[0]?.data || []).map(serializePlaylist).filter(Boolean),
      };
    },

    async fetchHome() {
      const mk = getMk();
      if (!mk || !mk.isAuthorized) {
        return {
          recently_played_albums: [],
          recently_played_playlists: [],
          recently_played_tracks: [],
          recommendations: [],
        };
      }
      const feed = {
        recently_played_albums: [],
        recently_played_playlists: [],
        recently_played_tracks: [],
        recommendations: [],
      };

      const fetchRecentContainers = async () => {
        const res1 = await apiGet('/v1/me/recent/played', { limit: 10 });
        const pushItems = (items) => {
          for (const item of items || []) {
            if (item.type === 'albums' || item.type === 'library-albums') {
              const a = serializeAlbum(item);
              if (a) feed.recently_played_albums.push(a);
            } else if (item.type === 'playlists' || item.type === 'library-playlists') {
              const p = serializePlaylist(item);
              if (p) feed.recently_played_playlists.push(p);
            }
          }
        };
        pushItems(res1?.data?.data);
        if (res1?.data?.next) {
          try {
            const res2 = await apiGet(res1.data.next);
            pushItems(res2?.data?.data);
          } catch (_) {}
        }
      };

      const fetchRecentTracks = async () => {
        const res = await apiGet('/v1/me/recent/played/tracks', { limit: 20 });
        feed.recently_played_tracks = (res?.data?.data || []).map(serializeTrack).filter(Boolean);
      };

      const fetchRecs = async () => {
        const recs = await getRecommendations(false);
        for (const rec of recs) {
          const title = rec?.attributes?.title?.stringForDisplay || rec?.attributes?.reason?.stringForDisplay || 'Recommended';
          const group = {
            id: String(rec.id || title),
            title: String(title),
            albums: [],
            playlists: [],
            tracks: [],
          };
          for (const child of rec?.relationships?.contents?.data || []) {
            if (child.type === 'albums' || child.type === 'library-albums') {
              const mapped = serializeAlbum(child);
              if (mapped) group.albums.push(mapped);
            } else if (child.type === 'playlists' || child.type === 'library-playlists') {
              const mapped = serializePlaylist(child);
              if (mapped) group.playlists.push(mapped);
            } else if (child.type === 'songs' || child.type === 'library-songs') {
              const mapped = serializeTrack(child);
              if (mapped) group.tracks.push(mapped);
            }
          }
          if (group.albums.length || group.playlists.length || group.tracks.length) {
            feed.recommendations.push(group);
          }
        }
      };

      const settled = await Promise.allSettled([
        fetchRecentContainers(),
        fetchRecentTracks(),
        fetchRecs(),
      ]);
      for (const s of settled) {
        if (s.status === 'rejected') {
          try { console.warn('[gpuiAm] fetchHome partial failure:', s.reason); } catch (_) {}
        }
      }

      return feed;
    },

    async fetchNewReleases(force = false) {
      const mk = getMk();
      if (!mk || !mk.isAuthorized) {
        return {
          for_you: [],
          new_music_mix: null,
          extra_shelves: [],
        };
      }

      const dateSortDesc = (a, b) =>
        String(b.release_date || b.release_year || '').localeCompare(
          String(a.release_date || a.release_year || '')
        );

      const recs = await getRecommendations(Boolean(force));
      const forYou = [];
      const seenForYouIds = new Set();
      let newMusicMix = null;
      const extraShelves = [];

      const pushForYouAlbum = (item) => {
        if (!item || (item.type !== 'albums' && item.type !== 'library-albums')) return;
        const mapped = serializeAlbum(item);
        if (mapped && mapped.id && !seenForYouIds.has(mapped.id)) {
          seenForYouIds.add(mapped.id);
          forYou.push(mapped);
        }
      };

      for (const rec of recs) {
        const id = String(rec.id || '');
        const title = String(
          rec?.attributes?.title?.stringForDisplay ||
          rec?.attributes?.reason?.stringForDisplay ||
          ''
        );
        const children = rec?.relationships?.contents?.data || [];

        if (id.startsWith('6-') || /made for you/i.test(title)) {
          if (!newMusicMix) {
            for (const child of children) {
              if (child.type === 'playlists' || child.type === 'library-playlists') {
                const plName = String(child?.attributes?.name || '');
                if (/new music/i.test(plName)) {
                  newMusicMix = serializePlaylist(child);
                  break;
                }
              }
            }
          }
        } else if (id.startsWith('9-') || /new releases?\s+for\s+you/i.test(title)) {
          for (const child of children) {
            pushForYouAlbum(child);
          }
          let nextUrl = rec?.relationships?.contents?.next || null;
          let pages = 0;
          while (nextUrl && pages < 2) {
            pages += 1;
            try {
              const nextRes = await apiGet(nextUrl);
              const nextItems = nextRes?.data?.data || [];
              if (!Array.isArray(nextItems) || nextItems.length === 0) break;
              for (const child of nextItems) {
                pushForYouAlbum(child);
              }
              nextUrl = nextRes?.data?.next || null;
            } catch (_) {
              break;
            }
          }
        } else if (
          /\b(new|latest)\b.*\breleases?\b/i.test(title) ||
          /\breleases?\b.*\b(new|latest)\b/i.test(title)
        ) {
          const group = {
            id: id || title,
            title: title || 'New Releases',
            albums: [],
            playlists: [],
            tracks: [],
          };
          for (const child of children) {
            if (child.type === 'albums' || child.type === 'library-albums') {
              const mapped = serializeAlbum(child);
              if (mapped) group.albums.push(mapped);
            } else if (child.type === 'playlists' || child.type === 'library-playlists') {
              const mapped = serializePlaylist(child);
              if (mapped) group.playlists.push(mapped);
            } else if (child.type === 'songs' || child.type === 'library-songs') {
              const mapped = serializeTrack(child);
              if (mapped) group.tracks.push(mapped);
            }
          }
          group.albums.sort(dateSortDesc);
          if (group.albums.length || group.playlists.length || group.tracks.length) {
            extraShelves.push(group);
          }
        }
      }

      forYou.sort(dateSortDesc);
      return {
        for_you: forYou,
        new_music_mix: newMusicMix,
        extra_shelves: extraShelves,
      };
    },

    async fetchLibrarySongs() {
      return await paginateLibrary('/v1/me/library/songs', serializeTrack, 5000, {
        include: 'albums,artists',
      });
    },

    async fetchLibraryAlbums() {
      return await paginateLibrary('/v1/me/library/albums', serializeAlbum, 2500);
    },

    async fetchLibraryArtists() {
      return await paginateLibrary('/v1/me/library/artists', serializeArtist, 2500, {
        include: 'catalog',
      });
    },

    async fetchLibraryPlaylists() {
      return await paginateLibrary('/v1/me/library/playlists', serializePlaylist, 500);
    },

    async fetchAlbumDetail(id, isLibrary) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      const sf = getStorefront(mk);
      const path = isLibrary
        ? `/v1/me/library/albums/${encodeURIComponent(id)}`
        : `/v1/catalog/${sf}/albums/${encodeURIComponent(id)}`;
      let res;
      try {
        res = await apiGet(path, { include: isLibrary ? 'tracks' : 'tracks,artists' });
      } catch (err) {
        if (!isLibrary) res = await apiGet(path, { include: 'tracks' });
        else throw err;
      }
      const item = res?.data?.data?.[0];
      if (!item) throw new Error('Album not found');
      const album = serializeAlbum(item);
      let tracks = await paginateRelNext(
        item.relationships?.tracks?.data || [],
        item.relationships?.tracks?.next,
        serializeTrack,
        1000
      );
      if (tracks.length === 0) {
        try {
          const trRes = await apiGet(`${path}/tracks`, { limit: 100 });
          tracks = await paginateRelNext(
            trRes?.data?.data || [],
            trRes?.data?.next,
            serializeTrack,
            1000
          );
        } catch (_) {}
      }
      for (const tr of tracks) {
        if (!tr.album_id) tr.album_id = album.id;
        if (!tr.artist_id && album.artist_id) tr.artist_id = album.artist_id;
      }
      return { kind: 'album', album, tracks };
    },

    async fetchPlaylistDetail(id, isLibrary) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      const sf = getStorefront(mk);
      const path = isLibrary
        ? `/v1/me/library/playlists/${encodeURIComponent(id)}`
        : `/v1/catalog/${sf}/playlists/${encodeURIComponent(id)}`;
      const res = await apiGet(path, { include: 'tracks' });
      const item = res?.data?.data?.[0];
      if (!item) throw new Error('Playlist not found');
      const playlist = serializePlaylist(item);
      let tracks = await paginateRelNext(
        item.relationships?.tracks?.data || [],
        item.relationships?.tracks?.next,
        serializeTrack,
        1000
      );
      if (tracks.length === 0) {
        try {
          const trRes = await apiGet(`${path}/tracks`, { limit: 100 });
          tracks = await paginateRelNext(
            trRes?.data?.data || [],
            trRes?.data?.next,
            serializeTrack,
            1000
          );
        } catch (_) {}
      }
      return { kind: 'playlist', playlist, tracks };
    },

    async fetchArtistDetail(id, isLibrary) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      const sf = getStorefront(mk);
      if (isLibrary) {
        let res;
        try {
          res = await apiGet(`/v1/me/library/artists/${encodeURIComponent(id)}`, {
            include: 'albums,catalog',
          });
        } catch (_) {
          res = await apiGet(`/v1/me/library/artists/${encodeURIComponent(id)}`, {
            include: 'albums',
          });
        }
        const item = res?.data?.data?.[0];
        if (!item) throw new Error('Artist not found');
        const artist = serializeArtist(item);
        let albums = await paginateRelNext(
          item.relationships?.albums?.data || [],
          item.relationships?.albums?.next,
          serializeAlbum,
          200
        );
        if (albums.length === 0) {
          try {
            const alRes = await apiGet(`/v1/me/library/artists/${encodeURIComponent(id)}/albums`, { limit: 100 });
            albums = await paginateRelNext(
              alRes?.data?.data || [],
              alRes?.data?.next,
              serializeAlbum,
              200
            );
          } catch (_) {}
        }

        let catalogId = artist.catalog_id;
        if (!catalogId) {
          try {
            const catRes = await apiGet(`/v1/me/library/artists/${encodeURIComponent(id)}/catalog`);
            const catItem = catRes?.data?.data?.[0];
            if (catItem?.id) {
              catalogId = String(catItem.id);
              artist.catalog_id = catalogId;
              if (!artist.artwork_url) {
                artist.artwork_url = extractArtworkUrl(catItem?.attributes?.artwork);
              }
            }
          } catch (_) {}
        }

        let top_songs = [];
        if (catalogId) {
          try {
            const catRes = await apiGet(`/v1/catalog/${sf}/artists/${encodeURIComponent(catalogId)}`, {
              include: 'albums',
              views: 'top-songs',
            });
            const catItem = catRes?.data?.data?.[0];
            if (catItem) {
              if (!artist.artwork_url) {
                artist.artwork_url = extractArtworkUrl(catItem?.attributes?.artwork);
              }
              top_songs = (catItem.views?.['top-songs']?.data || []).map(serializeTrack).filter(Boolean);
              const catAlbums = await paginateRelNext(
                catItem.relationships?.albums?.data || [],
                catItem.relationships?.albums?.next,
                serializeAlbum,
                150
              );
              const seenKeys = new Set(
                albums.map((a) => `${a.catalog_id || a.id}:${a.name.toLowerCase()}`)
              );
              for (const ca of catAlbums) {
                const key = `${ca.catalog_id || ca.id}:${ca.name.toLowerCase()}`;
                if (!seenKeys.has(key)) {
                  seenKeys.add(key);
                  albums.push(ca);
                }
              }
            }
          } catch (_) {}
        }

        return { kind: 'artist', artist, top_songs, albums };
      } else {
        const res = await apiGet(`/v1/catalog/${sf}/artists/${encodeURIComponent(id)}`, {
          include: 'albums',
          views: 'top-songs',
        });
        const item = res?.data?.data?.[0];
        if (!item) throw new Error('Artist not found');
        const artist = serializeArtist(item);
        const top_songs = (item.views?.['top-songs']?.data || []).map(serializeTrack).filter(Boolean);
        const albums = await paginateRelNext(
          item.relationships?.albums?.data || [],
          item.relationships?.albums?.next,
          serializeAlbum,
          150
        );
        return { kind: 'artist', artist, top_songs, albums };
      }
    },

    async fetchLyrics(catalogId, libraryId = null) {
      const mk = getMk();
      if (!mk || !mk.isAuthorized) return null;
      let catId = catalogId ? String(catalogId) : '';
      if (!catId && libraryId) {
        try {
          const catRes = await apiGet(`/v1/me/library/songs/${encodeURIComponent(libraryId)}/catalog`);
          const found = catRes?.data?.data?.[0]?.id;
          if (found) catId = String(found);
        } catch (_) {}
      }
      if (!catId) return null;
      const sf = getStorefront(mk);
      for (const endpoint of ['lyrics', 'syllable-lyrics']) {
        try {
          const res = await apiGet(`/v1/catalog/${sf}/songs/${encodeURIComponent(catId)}/${endpoint}`);
          const ttml = res?.data?.data?.[0]?.attributes?.ttml;
          if (typeof ttml === 'string' && ttml.trim().length > 0) {
            return ttml;
          }
        } catch (_) {}
      }
      return null;
    },

    async addToLibrary(kind, id) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      if (!mk.isAuthorized) throw new Error('Sign in first to add items to your library');
      const url = `https://api.music.apple.com/v1/me/library?ids[${encodeURIComponent(kind)}]=${encodeURIComponent(id)}`;
      const resp = await fetch(url, {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${mk.developerToken}`,
          'Music-User-Token': mk.musicUserToken,
        },
      });
      if (!resp.ok && resp.status !== 202) {
        throw new Error(`Add to library failed (${resp.status})`);
      }
      return true;
    },

    async signOut() {
      const mk = getMk();
      if (mk && typeof mk.unauthorize === 'function') {
        await mk.unauthorize();
      }
      for (const dom of ['', '; domain=.music.apple.com', '; domain=.apple.com']) {
        document.cookie = `media-user-token=; path=/${dom}; max-age=0; secure`;
      }
      return true;
    },
  };
})();
