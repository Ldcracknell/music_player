use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage, Resource,
    Window,
};

const DEFAULT_MAX_CACHED_IMAGES: usize = 160;
const MAX_CACHED_BYTES: usize = 32 * 1024 * 1024;
const SAME_FRAME_PROTECT_TICKS: u64 = 16;

struct CachedEntry {
    item: ImageCacheItem,
    last_used: u64,
    estimated_bytes: usize,
}

fn estimate_image_bytes(img: &RenderImage) -> usize {
    let sz = img.size(0);
    let w = sz.width.0.max(0) as usize;
    let h = sz.height.0.max(0) as usize;
    w.saturating_mul(h)
        .saturating_mul(4)
        .saturating_mul(img.frame_count().max(1))
}

fn find_evictable_lru<'a, V: 'a>(
    iter: impl Iterator<Item = (&'a u64, &'a V)>,
    now: u64,
    meta: impl Fn(&V) -> u64,
) -> Option<u64> {
    iter.filter(|(_, v)| now.saturating_sub(meta(v)) >= SAME_FRAME_PROTECT_TICKS)
        .min_by_key(|(_, v)| meta(v))
        .map(|(&k, _)| k)
}

/// Bounded LRU `gpui::ImageCache` enforcing both an entry count ceiling and a 32 MiB decoded
/// RGBA texture byte budget, with a 16-tick same-frame protection window.
pub struct LruImageCache {
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    tick: u64,
    entries: HashMap<u64, CachedEntry>,
}

impl LruImageCache {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_cx| Self {
            max_entries: DEFAULT_MAX_CACHED_IMAGES,
            max_bytes: MAX_CACHED_BYTES,
            total_bytes: 0,
            tick: 0,
            entries: HashMap::with_capacity(DEFAULT_MAX_CACHED_IMAGES),
        });
        cx.observe_release(&entity, |cache, cx| {
            cache.total_bytes = 0;
            for (_, entry) in std::mem::take(&mut cache.entries) {
                if let Some(Ok(image)) = entry.item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        entity
    }

    fn evict_excess(&mut self, now: u64, window: &mut Window, cx: &mut App) {
        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            let Some(lru_key) = find_evictable_lru(self.entries.iter(), now, |e| e.last_used)
            else {
                break;
            };
            if let Some(old) = self.entries.remove(&lru_key) {
                self.total_bytes = self.total_bytes.saturating_sub(old.estimated_bytes);
                if let Some(Ok(image)) = old.item.get() {
                    cx.drop_image(image, Some(window));
                }
            }
        }
    }
}

impl ImageCache for LruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::Result<Arc<RenderImage>, ImageCacheError>> {
        let key = gpui::hash(resource);

        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;

        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = now;
            let res = entry.item.use_image(window);
            if entry.estimated_bytes == 0
                && let Some(Ok(img)) = &res
            {
                let bytes = estimate_image_bytes(img);
                entry.estimated_bytes = bytes;
                self.total_bytes = self.total_bytes.saturating_add(bytes);
                if self.total_bytes > self.max_bytes {
                    self.evict_excess(now, window, cx);
                }
            }
            return res;
        }

        let item = ImageCacheItem::new(resource, cx);
        let res = item.use_image(window);
        let bytes = match &res {
            Some(Ok(img)) => estimate_image_bytes(img),
            _ => 0,
        };
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            CachedEntry {
                item,
                last_used: now,
                estimated_bytes: bytes,
            },
        );
        if self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            self.evict_excess(now, window, cx);
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_evictable_lru_respects_protect_window() {
        let mut map = HashMap::new();
        map.insert(1u64, 90u64);
        map.insert(2u64, 95u64);
        map.insert(3u64, 50u64);

        // At now=100, entries with last_used in 85..=100 are within SAME_FRAME_PROTECT_TICKS (16).
        // Only key 3 (delta=50 >= 16) is evictable.
        assert_eq!(find_evictable_lru(map.iter(), 100, |ts| *ts), Some(3));

        // If all entries are within 16 ticks, none should be evicted mid-frame.
        map.remove(&3);
        assert_eq!(find_evictable_lru(map.iter(), 100, |ts| *ts), None);

        // Once tick advances past protection window, oldest entry (1) becomes evictable.
        assert_eq!(find_evictable_lru(map.iter(), 106, |ts| *ts), Some(1));
    }
}
