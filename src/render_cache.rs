//! A small cache of rendered HTML, shared by every reader: by id and by the time of the
//! last change, so an edit makes a new entry and the old one is never served again.
//! Rights are not its business: whoever asks has been allowed to read the thing already.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// The stamp something was rendered at, and the rendering. `None` is remembered too: this
/// one cannot be shared and is rendered for each reader.
type Entry = (i128, Option<Arc<str>>);

pub struct RenderCache {
    entries: Mutex<HashMap<Uuid, Entry>>,
    size: usize,
}

impl RenderCache {
    pub fn new(size: usize) -> RenderCache {
        RenderCache {
            entries: Mutex::new(HashMap::new()),
            size: size.max(1),
        }
    }

    /// The rendering of `id` as of `stamp`: the remembered one, or what `render` makes
    /// now. When the cache is full it starts over; it holds what is being read.
    pub fn get(
        &self,
        id: Uuid,
        stamp: i128,
        render: impl FnOnce() -> Option<String>,
    ) -> Option<Arc<str>> {
        if let Some((at, html)) = self.entries.lock().unwrap().get(&id)
            && *at == stamp
        {
            return html.clone();
        }
        // Rendered outside the lock: two readers may both render, and one result stays.
        let html: Option<Arc<str>> = render().map(Arc::from);
        let mut entries = self.entries.lock().unwrap();
        if entries.len() >= self.size && !entries.contains_key(&id) {
            entries.clear();
        }
        entries.insert(id, (stamp, html.clone()));
        html
    }

    pub fn len(&self) -> usize {
        self.entries.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn a_rendering_is_made_once_per_id_and_stamp() {
        let cache = RenderCache::new(10);
        let made = Cell::new(0);
        let render = |text: &str| {
            made.set(made.get() + 1);
            Some(text.to_string())
        };
        assert!(cache.is_empty());
        assert_eq!(
            cache.get(id(1), 5, || render("<p>a</p>")).as_deref(),
            Some("<p>a</p>")
        );
        assert_eq!(
            cache.get(id(1), 5, || render("never")).as_deref(),
            Some("<p>a</p>")
        );
        assert_eq!(made.get(), 1);
        // Edited: rendered again, and the old rendering is gone.
        assert_eq!(
            cache.get(id(1), 6, || render("<p>b</p>")).as_deref(),
            Some("<p>b</p>")
        );
        assert_eq!(
            cache.get(id(1), 6, || render("never")).as_deref(),
            Some("<p>b</p>")
        );
        assert_eq!(
            cache.get(id(1), 5, || render("<p>a</p>")).as_deref(),
            Some("<p>a</p>")
        );
        assert_eq!(made.get(), 3);
        // Another message has its own.
        assert_eq!(
            cache.get(id(2), 5, || render("<p>c</p>")).as_deref(),
            Some("<p>c</p>")
        );
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn what_cannot_be_shared_is_remembered_as_such() {
        let cache = RenderCache::new(10);
        let asked = Cell::new(0);
        let none = || {
            asked.set(asked.get() + 1);
            None
        };
        assert_eq!(cache.get(id(1), 1, none), None);
        assert_eq!(cache.get(id(1), 1, none), None);
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_full_cache_starts_over() {
        let cache = RenderCache::new(2);
        for n in 1..=2 {
            cache.get(id(n), 1, || Some("x".into()));
        }
        assert_eq!(cache.len(), 2);
        // A known id does not empty it.
        cache.get(id(2), 2, || Some("y".into()));
        assert_eq!(cache.len(), 2);
        cache.get(id(3), 1, || Some("z".into()));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(id(3), 1, || None).as_deref(), Some("z"));
        assert_eq!(
            RenderCache::new(0)
                .get(id(1), 1, || Some("a".into()))
                .as_deref(),
            Some("a")
        );
    }
}
