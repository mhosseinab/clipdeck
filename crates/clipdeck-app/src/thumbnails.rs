//! Thumbnail LRU (behavior.md §13.3): 8 MiB of pixels, at most 256 entries
//! including failed loads. Keys are image file name, target size and file
//! revision; previews are downsampled, copies still use the original PNG.
use gpui::RenderImage;
use image::{Frame, ImageBuffer};
use std::collections::VecDeque;
use std::sync::Arc;

pub const BUDGET_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 256;
pub const MAX_PNG_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_PIXELS: usize = 16 * 1024 * 1024;
pub const MAX_NAME_BYTES: usize = 255;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// File revision (modification time in ns) so a rewritten file reloads.
    pub revision: u128,
}

#[derive(Default)]
pub struct ThumbnailCache {
    entries: VecDeque<(Key, Option<Arc<RenderImage>>, usize)>,
    bytes: usize,
}

impl ThumbnailCache {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns the cached thumbnail, loading it with `load` on a miss.
    /// `load` yields PNG bytes; `None` or an over-limit PNG caches a failure.
    pub fn get(&mut self, key: Key, load: impl FnOnce() -> Option<Vec<u8>>) -> Option<Arc<RenderImage>> {
        if let Some(pos) = self.entries.iter().position(|(k, ..)| *k == key) {
            let entry = self.entries.remove(pos).expect("entry");
            let image = entry.1.clone();
            self.entries.push_back(entry);
            return image;
        }
        // A new revision of the same file replaces its stale entries.
        let stale: Vec<usize> = self.entries.iter().enumerate().filter(|(_, (k, ..))| k.name == key.name && k.revision != key.revision).map(|(i, _)| i).collect();
        for i in stale.into_iter().rev() {
            let (_, _, size) = self.entries.remove(i).expect("stale");
            self.bytes -= size;
        }
        let image = if key.name.len() > MAX_NAME_BYTES { None } else { load().and_then(|png| decode(&png, key.width, key.height)) };
        let (image, size) = match image {
            Some((w, h, bgra)) => {
                let size = bgra.len();
                let buffer = ImageBuffer::from_raw(w, h, bgra).expect("buffer size");
                (Some(Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(buffer)]))), size)
            }
            None => (None, 0),
        };
        self.entries.push_back((key, image.clone(), size));
        self.bytes += size;
        while self.entries.len() > MAX_ENTRIES || (self.bytes > BUDGET_BYTES && self.entries.len() > 1) {
            let (_, _, size) = self.entries.pop_front().expect("entry");
            self.bytes -= size;
        }
        image
    }
}

/// Decodes and box-downsamples a PNG to fit `max_w`×`max_h`; returns BGRA.
pub fn decode(png: &[u8], max_w: u32, max_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    if png.len() > MAX_PNG_BYTES {
        return None;
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let header = decoder.read_header_info().ok()?;
    if (header.width as usize).saturating_mul(header.height as usize) > MAX_PIXELS {
        return None;
    }
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let (sw, sh) = (info.width as usize, info.height as usize);
    let channels = info.color_type.samples();
    let rgba = |x: usize, y: usize| -> [u8; 4] {
        let p = &buf[(y * sw + x) * channels..];
        match channels {
            1 => [p[0], p[0], p[0], 255],
            2 => [p[0], p[0], p[0], p[1]],
            3 => [p[0], p[1], p[2], 255],
            _ => [p[0], p[1], p[2], p[3]],
        }
    };
    let scale = (max_w.max(1) as f64 / sw as f64).min(max_h.max(1) as f64 / sh as f64).min(1.0);
    let (tw, th) = (((sw as f64 * scale).round() as usize).max(1), ((sh as f64 * scale).round() as usize).max(1));
    let mut out = Vec::with_capacity(tw * th * 4);
    for ty in 0..th {
        let (y0, y1) = (ty * sh / th, ((ty + 1) * sh / th).max(ty * sh / th + 1));
        for tx in 0..tw {
            let (x0, x1) = (tx * sw / tw, ((tx + 1) * sw / tw).max(tx * sw / tw + 1));
            let mut acc = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = rgba(x, y);
                    for i in 0..4 {
                        acc[i] += p[i] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            out.extend_from_slice(&[(acc[2] / n) as u8, (acc[1] / n) as u8, (acc[0] / n) as u8, (acc[3] / n) as u8]);
        }
    }
    Some((tw as u32, th as u32, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        // In-memory test data, not artwork.
        clipdeck_daemon::worker::encode_png(w as usize, h as usize, &vec![200u8; (w * h * 4) as usize])
    }

    fn key(name: &str, revision: u128) -> Key {
        Key { name: name.into(), width: 464, height: 300, revision }
    }

    #[test]
    fn downsamples_and_converts_to_bgra() {
        let (w, h, px) = decode(&png(1000, 500), 464, 300).unwrap();
        assert_eq!((w, h), (464, 232));
        assert_eq!(&px[..4], &[200, 200, 200, 200]);
    }

    #[test]
    fn caches_failures_and_bounds_entries_and_bytes() {
        let mut cache = ThumbnailCache::default();
        let mut loads = 0;
        assert!(cache.get(key("missing", 0), || { loads += 1; None }).is_none());
        assert!(cache.get(key("missing", 0), || { loads += 1; None }).is_none());
        assert_eq!(loads, 1, "failed loads are cached");
        for i in 0..300 {
            cache.get(key(&format!("f{i}"), 0), || None);
        }
        assert_eq!(cache.len(), MAX_ENTRIES);
        let big = png(464, 300);
        for i in 0..40 {
            cache.get(key(&format!("big{i}"), 0), || Some(big.clone()));
        }
        assert!(cache.bytes() <= BUDGET_BYTES);
    }

    #[test]
    fn new_revision_replaces_and_long_names_fail() {
        let mut cache = ThumbnailCache::default();
        cache.get(key("a", 1), || Some(png(10, 10)));
        cache.get(key("a", 2), || Some(png(10, 10)));
        assert_eq!(cache.len(), 1);
        assert!(cache.get(key(&"x".repeat(256), 0), || Some(png(10, 10))).is_none());
    }
}
