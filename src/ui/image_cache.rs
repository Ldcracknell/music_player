use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::{
    App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage, Resource,
    Window,
};

const DEFAULT_MAX_CACHED_IMAGES: usize = 320;

/// Bounded LRU implementation of `gpui::ImageCache` so decoded GPU textures don't grow without bound
/// when scrolling through large song, album, and artist libraries.
pub struct LruImageCache {
    max_entries: usize,
    tick: u64,
    entries: HashMap<u64, (ImageCacheItem, u64)>,
}

impl LruImageCache {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_cx| Self {
            max_entries: DEFAULT_MAX_CACHED_IMAGES,
            tick: 0,
            entries: HashMap::with_capacity(DEFAULT_MAX_CACHED_IMAGES),
        });
        cx.observe_release(&entity, |cache, cx| {
            for (_, (item, _)) in std::mem::take(&mut cache.entries) {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        entity
    }
}

impl ImageCache for LruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::Result<Arc<RenderImage>, ImageCacheError>> {
        let mut hasher = DefaultHasher::new();
        resource.hash(&mut hasher);
        let key = hasher.finish();

        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;

        if let Some((item, last_used)) = self.entries.get_mut(&key) {
            *last_used = now;
            return item.use_image(window);
        }

        if self.entries.len() >= self.max_entries
            && let Some((&lru_key, _)) = self.entries.iter().min_by_key(|(_, (_, ts))| *ts)
            && let Some((old_item, _)) = self.entries.remove(&lru_key)
            && let Some(Ok(image)) = old_item.get()
        {
            cx.drop_image(image, Some(window));
        }

        let item = ImageCacheItem::new(resource, cx);
        let res = item.use_image(window);
        self.entries.insert(key, (item, now));
        res
    }
}
