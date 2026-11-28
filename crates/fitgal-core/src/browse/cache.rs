//! Small in-memory caches for browsing: results that expire, pictures kept
//! under a byte budget, and the list of picture addresses the app may fetch.
//!
//! Every type here is plain data with no locking and no clock of its own: the
//! caller passes the current [`Instant`], so the tests can move time by hand.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::time::{Duration, Instant};

use url::Url;

use super::model::BrowseImage;

/// How many search pages are kept.
pub const SEARCH_CACHE_CAPACITY: usize = 30;
/// How many post bodies are kept.
pub const POST_CACHE_CAPACITY: usize = 60;
/// How long a search page or post body stays fresh.
pub const CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// The most picture bytes (as `data:` URL text) the picture cache holds.
pub const IMAGE_CACHE_BYTES: usize = 48 * 1024 * 1024;
/// How many picture addresses the registry remembers.
pub const REGISTRY_CAPACITY: usize = 2_000;

/// A cache whose entries expire after a fixed time and which holds at most
/// `capacity` entries (the oldest goes first).
#[derive(Debug)]
pub struct TtlCache<K, V> {
    capacity: usize,
    ttl: Duration,
    entries: HashMap<K, (V, Instant)>,
    /// Keys from oldest to newest insert.
    order: VecDeque<K>,
}

impl<K: Eq + Hash + Clone, V: Clone> TtlCache<K, V> {
    /// An empty cache. A `capacity` of 0 stores nothing.
    pub fn new(capacity: usize, ttl: Duration) -> TtlCache<K, V> {
        TtlCache {
            capacity,
            ttl,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// The value for `key`, or `None` when it is absent or older than the ttl
    /// at `now` (an expired entry is dropped).
    pub fn get(&mut self, key: &K, now: Instant) -> Option<V> {
        let (value, stored_at): &(V, Instant) = self.entries.get(key)?;
        if now.saturating_duration_since(*stored_at) >= self.ttl {
            self.remove(key);
            return None;
        }
        Some(value.clone())
    }

    /// Stores `value` under `key`, replacing an older one. At capacity the
    /// oldest entry is dropped first.
    pub fn insert(&mut self, key: K, value: V, now: Instant) {
        if self.capacity == 0 {
            return;
        }
        self.remove(&key);
        while self.entries.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, (value, now));
    }

    fn remove(&mut self, key: &K) {
        if self.entries.remove(key).is_some() {
            self.order.retain(|other: &K| other != key);
        }
    }
}

/// A picture cache with a byte budget; the least recently used picture goes
/// first.
#[derive(Debug)]
pub struct ImageCache {
    budget: usize,
    used: usize,
    entries: HashMap<String, BrowseImage>,
    /// Keys from least to most recently used.
    order: VecDeque<String>,
}

impl ImageCache {
    /// An empty cache that keeps at most `budget` bytes of `data:` URL text.
    pub fn new(budget: usize) -> ImageCache {
        ImageCache {
            budget,
            used: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// The picture for `key`, marking it as just used.
    pub fn get(&mut self, key: &str) -> Option<BrowseImage> {
        let image: BrowseImage = self.entries.get(key)?.clone();
        self.order.retain(|other: &String| other != key);
        self.order.push_back(key.to_owned());
        Some(image)
    }

    /// Stores `image`, dropping the least recently used pictures until it
    /// fits. A picture bigger than the whole budget is not stored.
    pub fn insert(&mut self, key: String, image: BrowseImage) {
        self.remove(&key);
        let cost: usize = image.data_url.len();
        if cost > self.budget {
            return;
        }
        while self.used + cost > self.budget {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(gone) = self.entries.remove(&oldest) {
                self.used -= gone.data_url.len();
            }
        }
        self.used += cost;
        self.order.push_back(key.clone());
        self.entries.insert(key, image);
    }

    fn remove(&mut self, key: &str) {
        if let Some(gone) = self.entries.remove(key) {
            self.used -= gone.data_url.len();
            self.order.retain(|other: &String| other != key);
        }
    }
}

/// The picture addresses the app read from posts, and so may fetch. The
/// oldest address is forgotten at capacity.
#[derive(Debug)]
pub struct UrlRegistry {
    capacity: usize,
    known: HashSet<Url>,
    /// Addresses from oldest to newest.
    order: VecDeque<Url>,
}

impl UrlRegistry {
    /// An empty registry holding at most `capacity` addresses.
    pub fn new(capacity: usize) -> UrlRegistry {
        UrlRegistry {
            capacity,
            known: HashSet::new(),
            order: VecDeque::new(),
        }
    }

    /// Remembers `url`. One already known becomes the newest.
    pub fn add(&mut self, url: Url) {
        if self.capacity == 0 {
            return;
        }
        if self.known.contains(&url) {
            self.order.retain(|other: &Url| other != &url);
            self.order.push_back(url);
            return;
        }
        while self.known.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.known.remove(&oldest);
        }
        self.known.insert(url.clone());
        self.order.push_back(url);
    }

    /// Whether `url` was added and not yet forgotten.
    pub fn contains(&self, url: &Url) -> bool {
        self.known.contains(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL: Duration = Duration::from_secs(60);

    fn image(size: usize) -> BrowseImage {
        BrowseImage {
            mime: "image/png",
            data_url: "x".repeat(size),
        }
    }

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn an_entry_expires_after_the_ttl() {
        let start: Instant = Instant::now();
        let mut cache: TtlCache<String, u32> = TtlCache::new(4, TTL);
        cache.insert("a".to_owned(), 1, start);
        assert_eq!(
            cache.get(&"a".to_owned(), start + Duration::from_secs(59)),
            Some(1)
        );
        assert_eq!(cache.get(&"a".to_owned(), start + TTL), None);
        assert_eq!(cache.get(&"a".to_owned(), start), None);
    }

    #[test]
    fn the_oldest_entry_goes_first_at_capacity() {
        let now: Instant = Instant::now();
        let mut cache: TtlCache<u32, u32> = TtlCache::new(2, TTL);
        cache.insert(1, 10, now);
        cache.insert(2, 20, now);
        cache.insert(3, 30, now);
        assert_eq!(cache.get(&1, now), None);
        assert_eq!(cache.get(&2, now), Some(20));
        assert_eq!(cache.get(&3, now), Some(30));
    }

    #[test]
    fn inserting_a_key_again_replaces_it_and_renews_its_age() {
        let start: Instant = Instant::now();
        let later: Instant = start + Duration::from_secs(50);
        let mut cache: TtlCache<u32, u32> = TtlCache::new(2, TTL);
        cache.insert(1, 10, start);
        cache.insert(2, 20, start);
        cache.insert(1, 11, later);
        cache.insert(3, 30, later);
        // Key 2 was the oldest, so room for 3 was made by dropping it.
        assert_eq!(cache.get(&2, later), None);
        // Key 1 is replaced and counts from the second insert: at 109 s it
        // is 59 s old (fresh); at 110 s it has reached the ttl.
        assert_eq!(cache.get(&1, start + Duration::from_secs(109)), Some(11));
        assert_eq!(cache.get(&1, start + Duration::from_secs(110)), None);
    }

    #[test]
    fn the_image_cache_drops_the_least_recently_used_over_budget() {
        let mut cache: ImageCache = ImageCache::new(10);
        cache.insert("a".to_owned(), image(4));
        cache.insert("b".to_owned(), image(4));
        // Reading "a" makes "b" the least recently used.
        assert!(cache.get("a").is_some());
        cache.insert("c".to_owned(), image(4));
        assert!(cache.get("b").is_none());
        assert!(cache.get("a").is_some());
        assert!(cache.get("c").is_some());
    }

    #[test]
    fn an_image_bigger_than_the_budget_is_not_stored() {
        let mut cache: ImageCache = ImageCache::new(10);
        cache.insert("a".to_owned(), image(4));
        cache.insert("big".to_owned(), image(11));
        assert!(cache.get("big").is_none());
        assert!(cache.get("a").is_some());
    }

    #[test]
    fn replacing_an_image_does_not_count_it_twice() {
        let mut cache: ImageCache = ImageCache::new(10);
        cache.insert("a".to_owned(), image(8));
        cache.insert("a".to_owned(), image(9));
        assert_eq!(cache.get("a").map(|found| found.data_url.len()), Some(9));
    }

    #[test]
    fn the_registry_forgets_the_oldest_address_at_capacity() {
        let mut registry: UrlRegistry = UrlRegistry::new(2);
        registry.add(url("https://a.test/1.png"));
        registry.add(url("https://a.test/2.png"));
        registry.add(url("https://a.test/3.png"));
        assert!(!registry.contains(&url("https://a.test/1.png")));
        assert!(registry.contains(&url("https://a.test/2.png")));
        assert!(registry.contains(&url("https://a.test/3.png")));
    }

    #[test]
    fn adding_a_known_address_again_makes_it_the_newest() {
        let mut registry: UrlRegistry = UrlRegistry::new(2);
        registry.add(url("https://a.test/1.png"));
        registry.add(url("https://a.test/2.png"));
        registry.add(url("https://a.test/1.png"));
        registry.add(url("https://a.test/3.png"));
        assert!(registry.contains(&url("https://a.test/1.png")));
        assert!(!registry.contains(&url("https://a.test/2.png")));
        assert!(registry.contains(&url("https://a.test/3.png")));
    }

    #[test]
    fn the_registry_does_not_know_an_address_that_was_never_added() {
        let mut registry: UrlRegistry = UrlRegistry::new(2);
        registry.add(url("https://a.test/1.png"));
        assert!(!registry.contains(&url("http://a.test/1.png")));
    }
}
