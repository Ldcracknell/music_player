(() => {
  if (window.__gpuiAmInstalled) return;
  window.__gpuiAmInstalled = true;

  const emit = (obj) => {
    try {
      if (typeof window.__gpuiBridge === 'function') {
        window.__gpuiBridge(JSON.stringify(obj));
      }
    } catch (_) {}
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
    const catalogId = playParams.catalogId
      ? String(playParams.catalogId)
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

    const albumId =
      item.relationships?.albums?.data?.[0]?.id ||
      attrs.albumId ||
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
    return {
      id,
      name: String(attrs.name || 'Untitled Album'),
      artist: String(attrs.artistName || ''),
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
    return {
      id,
      name: String(attrs.name || 'Unknown Artist'),
      artwork_url: extractArtworkUrl(attrs.artwork),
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
  const bindEvents = () => {
    const mk = getMk();
    const events = window.MusicKit?.Events;
    if (!mk || !events || mk.__gpuiEventsBound) return;
    mk.__gpuiEventsBound = true;

    const emitSnapshot = () => {
      const s = getSnapshot();
      if (s.snapshot) {
        emit({ type: 'snapshot', snapshot: s.snapshot });
      }
    };

    for (const evName of [
      events.playbackStateDidChange,
      events.nowPlayingItemDidChange,
      events.queueItemsDidChange,
      events.queuePositionDidChange,
      events.shuffleModeDidChange,
      events.repeatModeDidChange,
      events.playbackVolumeDidChange,
    ]) {
      if (evName) mk.addEventListener(evName, emitSnapshot);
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
          emit({
            type: 'auth',
            is_authorized: Boolean(mk.isAuthorized),
            storefront_id: getStorefront(mk),
          });
        });
      }
    }

    if (events.mediaPlaybackError) {
      mk.addEventListener(events.mediaPlaybackError, (err) => {
        const message = err?.message || err?.description || String(err || 'Playback error');
        emit({ type: 'error', message });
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

  const paginateLibrary = async (path, mapper, maxItems = 4000) => {
    const mk = getMk();
    if (!mk || !mk.isAuthorized) return [];
    const results = [];
    let offset = 0;
    const limit = 100;
    while (results.length < maxItems) {
      const res = await mk.api.music(path, { limit, offset });
      const items = res?.data?.data;
      if (!Array.isArray(items) || items.length === 0) break;
      for (const item of items) {
        const mapped = mapper(item);
        if (mapped) results.push(mapped);
      }
      if (!res?.data?.next || items.length < limit) break;
      offset += items.length;
    }
    return results;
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
        document.cookie = `media-user-token=${token}${exp}`;
        if (storefrontId) {
          document.cookie = `itua=${storefrontId}${exp}`;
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

    async playTracks(playIds, startIndex = 0, shuffle = false) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      mk.shuffleMode = shuffle ? 1 : 0;
      await mk.setQueue({
        songs: playIds,
        startWith: Math.max(0, startIndex),
        startPlaying: true,
      });
      if (Number(mk.playbackState) !== 2 && Number(mk.playbackState) !== 1) {
        try { await mk.play(); } catch (_) {}
      }
      return getSnapshot().snapshot;
    },

    async playContainer(kind, id, shuffle = false) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      mk.shuffleMode = shuffle ? 1 : 0;
      await mk.setQueue({
        [kind]: id,
        startPlaying: true,
      });
      if (Number(mk.playbackState) !== 2 && Number(mk.playbackState) !== 1) {
        try { await mk.play(); } catch (_) {}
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
      if (Number(mk.currentPlaybackTime || 0) > 3.0) {
        await mk.seekToTime(0);
      } else {
        await mk.skipToPreviousItem();
      }
      return getSnapshot().snapshot;
    },

    async seek(secs) {
      const mk = getMk();
      if (!mk) return null;
      await mk.seekToTime(Math.max(0, Number(secs) || 0));
      return getSnapshot().snapshot;
    },

    async setVolume(vol) {
      const mk = getMk();
      if (!mk) return null;
      mk.volume = Math.max(0, Math.min(1, Number(vol) || 0));
      return getSnapshot().snapshot;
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
      await mk.playNext({ song: playId });
      return getSnapshot().snapshot;
    },

    async playLater(playId) {
      const mk = getMk();
      if (!mk) return null;
      await mk.playLater({ song: playId });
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

      try {
        const res = await apiGet('/v1/me/recent/played', { limit: 20 });
        for (const item of res?.data?.data || []) {
          if (item.type === 'albums' || item.type === 'library-albums') {
            feed.recently_played_albums.push(serializeAlbum(item));
          } else if (item.type === 'playlists' || item.type === 'library-playlists') {
            feed.recently_played_playlists.push(serializePlaylist(item));
          }
        }
      } catch (_) {}

      try {
        const res = await apiGet('/v1/me/recent/played/tracks', { limit: 20 });
        feed.recently_played_tracks = (res?.data?.data || []).map(serializeTrack).filter(Boolean);
      } catch (_) {}

      try {
        const res = await apiGet('/v1/me/recommendations', { limit: 30 });
        for (const rec of res?.data?.data || []) {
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
              group.albums.push(serializeAlbum(child));
            } else if (child.type === 'playlists' || child.type === 'library-playlists') {
              group.playlists.push(serializePlaylist(child));
            } else if (child.type === 'songs' || child.type === 'library-songs') {
              group.tracks.push(serializeTrack(child));
            }
          }
          if (group.albums.length || group.playlists.length || group.tracks.length) {
            feed.recommendations.push(group);
          }
        }
      } catch (_) {}

      return feed;
    },

    async fetchNewReleases() {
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

      const res = await apiGet('/v1/me/recommendations', { limit: 30 });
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

      for (const rec of res?.data?.data || []) {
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
      return await paginateLibrary('/v1/me/library/songs', serializeTrack, 5000);
    },

    async fetchLibraryAlbums() {
      return await paginateLibrary('/v1/me/library/albums', serializeAlbum, 2500);
    },

    async fetchLibraryArtists() {
      return await paginateLibrary('/v1/me/library/artists', serializeArtist, 2500);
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
      const res = await apiGet(path, { include: 'tracks' });
      const item = res?.data?.data?.[0];
      if (!item) throw new Error('Album not found');
      const album = serializeAlbum(item);
      let tracks = (item.relationships?.tracks?.data || []).map(serializeTrack).filter(Boolean);
      if (tracks.length === 0) {
        try {
          const trRes = await apiGet(`${path}/tracks`, { limit: 100 });
          tracks = (trRes?.data?.data || []).map(serializeTrack).filter(Boolean);
        } catch (_) {}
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
      let tracks = (item.relationships?.tracks?.data || []).map(serializeTrack).filter(Boolean);
      if (tracks.length === 0) {
        try {
          const trRes = await apiGet(`${path}/tracks`, { limit: 100 });
          tracks = (trRes?.data?.data || []).map(serializeTrack).filter(Boolean);
        } catch (_) {}
      }
      return { kind: 'playlist', playlist, tracks };
    },

    async fetchArtistDetail(id, isLibrary) {
      const mk = getMk();
      if (!mk) throw new Error('MusicKit not ready');
      const sf = getStorefront(mk);
      if (isLibrary) {
        const res = await apiGet(`/v1/me/library/artists/${encodeURIComponent(id)}`, { include: 'albums' });
        const item = res?.data?.data?.[0];
        if (!item) throw new Error('Artist not found');
        const artist = serializeArtist(item);
        let albums = (item.relationships?.albums?.data || []).map(serializeAlbum).filter(Boolean);
        if (albums.length === 0) {
          try {
            const alRes = await apiGet(`/v1/me/library/artists/${encodeURIComponent(id)}/albums`, { limit: 100 });
            albums = (alRes?.data?.data || []).map(serializeAlbum).filter(Boolean);
          } catch (_) {}
        }
        return { kind: 'artist', artist, top_songs: [], albums };
      } else {
        const res = await apiGet(`/v1/catalog/${sf}/artists/${encodeURIComponent(id)}`, {
          include: 'albums',
          views: 'top-songs',
        });
        const item = res?.data?.data?.[0];
        if (!item) throw new Error('Artist not found');
        const artist = serializeArtist(item);
        const top_songs = (item.views?.['top-songs']?.data || []).map(serializeTrack).filter(Boolean);
        const albums = (item.relationships?.albums?.data || []).map(serializeAlbum).filter(Boolean);
        return { kind: 'artist', artist, top_songs, albums };
      }
    },

    async fetchLyrics(catalogId) {
      const mk = getMk();
      if (!mk || !mk.isAuthorized || !catalogId) return null;
      const sf = getStorefront(mk);
      try {
        const res = await apiGet(`/v1/catalog/${sf}/songs/${encodeURIComponent(catalogId)}/lyrics`);
        const ttml = res?.data?.data?.[0]?.attributes?.ttml;
        return typeof ttml === 'string' ? ttml : null;
      } catch (_) {
        return null;
      }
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
