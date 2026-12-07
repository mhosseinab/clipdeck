//! Link previews (behavior.md, settings table `generateLinkPreviews`): when on,
//! a link card may fetch `<origin>/favicon.ico` with a 4000 ms budget and a
//! 512 KiB cap, cached per origin (failures too). When off, nothing is fetched.
//!
//! Fetches run on short-lived threads and report through `AppEvent::Favicon`;
//! only the main-thread dispatcher touches the cache.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use crate::events::{AppEvent, EventLoopProxy};

pub const TIMEOUT: Duration = Duration::from_millis(4000);
pub const MAX_BYTES: u64 = 512 * 1024;
/// Cached origins, successes and failures alike.
pub const MAX_ENTRIES: usize = 256;
/// Fetches in flight at once.
pub const MAX_PENDING: usize = 4;

/// `scheme://host[:port]` of an http(s) URL, lowercased; None otherwise.
pub fn origin(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(format!("{scheme}://{}", host.to_ascii_lowercase()))
}

/// Per-origin favicon cache owned by the main thread.
#[derive(Default)]
pub struct FaviconCache {
    entries: HashMap<String, Option<Arc<Vec<u8>>>>,
    order: VecDeque<String>,
    pending: HashSet<String>,
}

impl FaviconCache {
    /// The icon bytes for an origin, once fetched successfully.
    pub fn get(&self, origin: &str) -> Option<Arc<Vec<u8>>> {
        self.entries.get(origin).cloned().flatten()
    }

    /// Claims an origin for fetching: false when cached, in flight, or the
    /// in-flight budget is used up.
    pub fn begin(&mut self, origin: &str) -> bool {
        if self.entries.contains_key(origin) || self.pending.contains(origin) || self.pending.len() >= MAX_PENDING {
            return false;
        }
        self.pending.insert(origin.to_owned())
    }

    /// Records a finished fetch; ignores origins that were never claimed.
    pub fn finish(&mut self, origin: String, icon: Option<Vec<u8>>) {
        if !self.pending.remove(&origin) {
            return;
        }
        if self.entries.insert(origin.clone(), icon.map(Arc::new)).is_none() {
            self.order.push_back(origin);
        }
        while self.order.len() > MAX_ENTRIES {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            }
        }
    }
}

/// Starts one fetch; the result arrives as `AppEvent::Favicon`.
pub fn spawn_fetch(origin: String, events: EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        let icon = fetch(&format!("{origin}/favicon.ico"));
        events.send_event(AppEvent::Favicon { origin, icon }).ok();
    });
}

/// GET with the contract budget; bodies over the cap or not an image fail.
pub fn fetch(url: &str) -> Option<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .max_redirects(3)
        .user_agent("ClipDeck")
        .build()
        .into();
    let mut response = agent.get(url).call().ok()?;
    let bytes = response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().ok()?;
    is_image(&bytes).then_some(bytes)
}

/// ICO or PNG magic: servers often answer `/favicon.ico` with an HTML page.
pub fn is_image(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0, 0, 1, 0]) || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn origins_are_http_only_and_drop_paths_and_credentials() {
        assert_eq!(origin("https://Example.com/a/b?c#d").as_deref(), Some("https://example.com"));
        assert_eq!(origin("http://user:pw@host:8080/x").as_deref(), Some("http://host:8080"));
        assert_eq!(origin("ftp://example.com"), None);
        assert_eq!(origin("javascript:alert(1)"), None);
        assert_eq!(origin("https:///nohost"), None);
    }

    #[test]
    fn cache_bounds_pending_and_entries_and_remembers_failures() {
        let mut cache = FaviconCache::default();
        for i in 0..MAX_PENDING {
            assert!(cache.begin(&format!("https://{i}")));
        }
        assert!(!cache.begin("https://extra"), "in-flight budget");
        cache.finish("https://0".into(), None);
        assert!(!cache.begin("https://0"), "a failure is cached too");
        cache.finish("https://never-claimed".into(), Some(vec![1]));
        assert!(cache.get("https://never-claimed").is_none());
        for i in 0..MAX_ENTRIES + 10 {
            let o = format!("https://e{i}");
            assert!(cache.begin(&o));
            cache.finish(o, Some(vec![0, 0, 1, 0]));
        }
        assert!(cache.entries.len() <= MAX_ENTRIES);
        assert!(cache.get(&format!("https://e{}", MAX_ENTRIES + 9)).is_some());
    }

    /// One-shot local HTTP server returning `body`.
    fn serve(body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            stream.read(&mut buf).ok();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all(head.as_bytes()).ok();
            stream.write_all(&body).ok();
        });
        format!("http://127.0.0.1:{port}/favicon.ico")
    }

    #[test]
    fn fetch_accepts_icons_and_rejects_html_and_oversized_bodies() {
        // Local requests must not go through an environment proxy.
        std::env::set_var("NO_PROXY", "127.0.0.1");
        std::env::set_var("no_proxy", "127.0.0.1");
        let icon = [vec![0, 0, 1, 0], vec![7; 60]].concat();
        assert_eq!(fetch(&serve(icon.clone())), Some(icon));
        assert_eq!(fetch(&serve(b"<html>not found</html>".to_vec())), None);
        let mut huge = vec![0, 0, 1, 0];
        huge.resize(MAX_BYTES as usize + 1, 0);
        assert_eq!(fetch(&serve(huge)), None);
    }
}
