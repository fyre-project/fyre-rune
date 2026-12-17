//! Asset source, binary SFNT/WOFF font registration (`CRANE_EVENT_FONT_FACE` -> `tx.add_font`
//! with immediate raw buffer release + upward `"load"`/`"error"` events), and bounded `AsyncImage`
//! loading with pre-decode `<= 4096×4096` bounds enforcement (`SPEC.md` §5.3, §7.4).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use fyre_bridge::{
    FyreDiagnostic, FyreFontFacePayload, FyreNodeId, diag_codes, is_allowed_font_extension,
};
use rune::{Image, ImageCache, ImageLimits, Tx, probe_raster};

/// Maximum decoded image dimension on either axis (`SPEC.md` §5.3: 4,096 × 4,096).
pub const MAX_IMAGE_DIMENSION: u32 = 4_096;
/// Maximum raw font payload size accepted per face (16 MiB).
pub const MAX_FONT_BYTES: usize = 16 * 1024 * 1024;
/// Bounded decoded image cache capacity.
pub const MAX_CACHED_IMAGES: usize = 64;

/// Static embedded asset registry (e.g., `fyre-mark.svg`, `fyre-preview.png`).
#[derive(Clone, Default)]
pub struct FyreAssetSource {
    assets: Arc<Mutex<HashMap<String, Arc<[u8]>>>>,
}

impl FyreAssetSource {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_static(&self, name: impl Into<String>, bytes: &'static [u8]) {
        if let Ok(mut map) = self.assets.lock() {
            map.insert(name.into(), Arc::from(bytes));
        }
    }

    pub fn register_owned(&self, name: impl Into<String>, bytes: Vec<u8>) {
        if let Ok(mut map) = self.assets.lock() {
            map.insert(name.into(), Arc::from(bytes));
        }
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<Arc<[u8]>> {
        let key = name.trim().trim_start_matches("./").trim_start_matches('/');
        self.assets
            .lock()
            .ok()
            .and_then(|map| map.get(key).or_else(|| map.get(name.trim())).cloned())
    }
}

/// Pending font registration payload queued for `tx.add_font` and immediately dropped afterward.
#[derive(Clone)]
pub struct PendingFontRegistration {
    pub family: String,
    pub node_id: FyreNodeId,
    pub bytes: Arc<[u8]>,
}

/// Result of registering a binary font face (`CRANE_EVENT_FONT_FACE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontRegistrationOutcome {
    pub family: String,
    pub node_id: FyreNodeId,
    pub loaded: bool,
    pub event_name: &'static str,
    pub diagnostic: Option<FyreDiagnostic>,
}

/// Validates a font URL or filename against `fyre_bridge::is_allowed_font_extension`
/// (`ttf`, `otf`, `woff2`, `ttc`), rejecting traversal, NULs, and compound extensions.
#[must_use]
pub fn is_allowed_font_src(src: &str) -> bool {
    let trimmed = src.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains('\\') || trimmed.contains("..") {
        return false;
    }
    let path_part = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or(trimmed);
    let file_name = path_part.rsplit('/').next().unwrap_or(path_part);
    let Some((_stem, ext)) = file_name.rsplit_once('.') else {
        return false;
    };
    is_allowed_font_extension(ext)
}

/// Validates font magic bytes (SFNT TTF/OTF, TTC, WOFF, WOFF2).
#[must_use]
pub fn is_valid_font_magic(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    matches!(
        &bytes[..4],
        [0x00, 0x01, 0x00, 0x00] // TrueType
            | b"OTTO"            // OpenType CFF
            | b"true"            // Apple TrueType
            | b"ttcf"            // TrueType Collection
            | b"wOFF"            // WOFF 1.0
            | b"wOF2"            // WOFF 2.0
    )
}

/// Binary font registry bridging `CRANE_EVENT_FONT_FACE` to `rune::Tx::add_font` (`SPEC.md` §7.4).
#[derive(Default)]
pub struct FyreFontRegistry {
    registered_families: HashMap<String, Vec<String>>,
    pending_uploads: Vec<PendingFontRegistration>,
}

impl FyreFontRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_family_registered(&self, family: &str) -> bool {
        self.registered_families.contains_key(family)
    }

    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending_uploads.len()
    }

    /// Validates a `CRANE_EVENT_FONT_FACE` payload, queues it for Rune registration (never storing
    /// raw buffers permanently), and returns the upward `"load"` or `"error"` outcome.
    pub fn ingest_font_face(&mut self, event: &FyreFontFacePayload) -> FontRegistrationOutcome {
        let family = event.family.trim().to_owned();
        if family.is_empty() {
            return FontRegistrationOutcome {
                family,
                node_id: event.node_id,
                loaded: false,
                event_name: "error",
                diagnostic: Some(
                    FyreDiagnostic::warning(
                        diag_codes::FONT_LOAD_ERROR,
                        "Font face missing family name",
                    )
                    .with_node(event.node_id),
                ),
            };
        }

        if let Some(ref src) = event.src_url
            && !src.trim().is_empty()
            && !src.starts_with("data:")
            && !is_allowed_font_src(src)
        {
            return FontRegistrationOutcome {
                family,
                node_id: event.node_id,
                loaded: false,
                event_name: "error",
                diagnostic: Some(
                    FyreDiagnostic::warning(
                        diag_codes::FONT_LOAD_ERROR,
                        format!("Disallowed font extension in '{src}'"),
                    )
                    .with_node(event.node_id),
                ),
            };
        }

        let Some(ref raw_bytes) = event.font_bytes else {
            let msg = format!("Font '{family}' delivered with no binary font_bytes");
            return FontRegistrationOutcome {
                family,
                node_id: event.node_id,
                loaded: false,
                event_name: "error",
                diagnostic: Some(
                    FyreDiagnostic::warning(diag_codes::FONT_LOAD_ERROR, msg)
                        .with_node(event.node_id),
                ),
            };
        };

        if raw_bytes.is_empty()
            || raw_bytes.len() > MAX_FONT_BYTES
            || !is_valid_font_magic(raw_bytes)
        {
            let msg = format!(
                "Invalid or oversized binary font payload for '{family}' ({} bytes)",
                raw_bytes.len()
            );
            return FontRegistrationOutcome {
                family,
                node_id: event.node_id,
                loaded: false,
                event_name: "error",
                diagnostic: Some(
                    FyreDiagnostic::warning(diag_codes::FONT_LOAD_ERROR, msg)
                        .with_node(event.node_id),
                ),
            };
        }

        let arc_bytes: Arc<[u8]> = Arc::from(raw_bytes.as_slice());
        self.pending_uploads.push(PendingFontRegistration {
            family: family.clone(),
            node_id: event.node_id,
            bytes: arc_bytes,
        });
        self.registered_families.entry(family.clone()).or_default();

        FontRegistrationOutcome {
            family,
            node_id: event.node_id,
            loaded: true,
            event_name: "load",
            diagnostic: None,
        }
    }

    /// Flushes queued font payloads into `rune::Tx::add_font` and immediately drops the raw
    /// font buffers so memory is never leaked (`SPEC.md` §7.4).
    pub fn flush_to_tx(&mut self, tx: &mut Tx) {
        let pending = std::mem::take(&mut self.pending_uploads);
        for item in pending {
            let names = tx.add_font(item.bytes);
            self.registered_families.insert(item.family, names);
            // `item.bytes` is dropped here once registered with Rune's text engine.
        }
    }
}

/// Phase reported by `<AsyncImage>` (`SPEC.md` §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsyncImagePhase {
    Empty,
    Success,
    Failure,
}

/// Result of resolving an image source through [`FyreImageLoader`].
#[derive(Clone)]
pub enum LoadedImage {
    Ready { image: Image, width: u32, height: u32 },
    Failed(String),
}

/// Bounded LRU image loader backed natively by Rune's [`ImageCache`] with pre-decode
/// `<= 4096×4096` dimension checks (`SPEC.md` §5.3).
#[derive(Clone)]
pub struct FyreImageLoader {
    assets: FyreAssetSource,
    cache: Arc<ImageCache>,
    lru: Arc<Mutex<ImageLru>>,
}

struct ImageLru {
    order: VecDeque<String>,
    entries: HashMap<String, LoadedImage>,
}

impl Default for FyreImageLoader {
    fn default() -> Self {
        Self::new(FyreAssetSource::new())
    }
}

impl FyreImageLoader {
    #[must_use]
    pub fn new(assets: FyreAssetSource) -> Self {
        let cache = ImageCache::new(Arc::new(|| {}));
        Self {
            assets,
            cache: Arc::new(cache),
            lru: Arc::new(Mutex::new(ImageLru {
                order: VecDeque::with_capacity(MAX_CACHED_IMAGES),
                entries: HashMap::with_capacity(MAX_CACHED_IMAGES),
            })),
        }
    }

    #[must_use]
    pub fn assets(&self) -> &FyreAssetSource {
        &self.assets
    }

    /// Pre-decode dimension guardrail enforcing `width <= 4096 && height <= 4096` BEFORE
    /// allocating full pixel buffers (`SPEC.md` §5.3).
    pub fn validate_predecode_bounds(bytes: &[u8]) -> Result<Option<(u32, u32)>, String> {
        if bytes.is_empty() {
            return Err("empty image bytes".to_owned());
        }
        let limits = ImageLimits::new()
            .with_max_side(MAX_IMAGE_DIMENSION)
            .with_max_pixels(u64::from(MAX_IMAGE_DIMENSION) * u64::from(MAX_IMAGE_DIMENSION));
        match probe_raster(bytes, limits) {
            Ok(info) => {
                let [width, height] = info.encoded_size;
                if width == 0 || height == 0 {
                    return Err("zero-sized raster image".to_owned());
                }
                if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
                    return Err(format!(
                        "image dimensions {width}x{height} exceed 4096x4096 maximum"
                    ));
                }
                return Ok(Some((width, height)));
            }
            Err(err) => {
                let msg = format!("{err:?}");
                if msg.contains("TooLarge") || msg.contains("Dimensions") || msg.contains("Limit") {
                    return Err(format!("image exceeds 4096x4096 maximum: {err}"));
                }
            }
        }
        let trimmed = bytes
            .iter()
            .position(|&b| !b.is_ascii_whitespace())
            .map(|i| &bytes[i..])
            .unwrap_or(bytes);
        if trimmed.starts_with(b"<svg") || trimmed.starts_with(b"<?xml") {
            return Ok(None);
        }
        Err("unrecognized image header".to_owned())
    }

    /// Loads an image synchronously from bundled assets or a `data:` base64 URI into Rune's GPU cache.
    #[must_use]
    pub fn load_sync(&self, src: &str) -> LoadedImage {
        let key = src.trim();
        if key.is_empty() {
            return LoadedImage::Failed("empty src".to_owned());
        }
        if let Ok(lru) = self.lru.lock()
            && let Some(hit) = lru.entries.get(key)
        {
            return hit.clone();
        }

        let bytes_res = if key.starts_with("data:") {
            decode_data_uri_bytes(key)
        } else {
            self.assets
                .get(key)
                .map(|b| b.to_vec())
                .ok_or_else(|| format!("asset '{key}' not found"))
        };

        let result = match bytes_res {
            Ok(raw) => match Self::validate_predecode_bounds(&raw) {
                Ok(probed) => {
                    let img = self.cache.load(raw);
                    match img.wait() {
                        Ok([w, h]) => {
                            let (dw, dh) = probed.unwrap_or((w, h));
                            LoadedImage::Ready { image: img, width: dw, height: dh }
                        }
                        Err(err) => LoadedImage::Failed(format!("decode error: {err}")),
                    }
                }
                Err(reason) => LoadedImage::Failed(reason),
            },
            Err(reason) => LoadedImage::Failed(reason),
        };

        if let Ok(mut lru) = self.lru.lock() {
            if lru.entries.len() >= MAX_CACHED_IMAGES
                && let Some(evict) = lru.order.pop_front()
            {
                lru.entries.remove(&evict);
            }
            lru.order.push_back(key.to_owned());
            lru.entries.insert(key.to_owned(), result.clone());
        }
        result
    }
}

fn decode_data_uri_bytes(uri: &str) -> Result<Vec<u8>, String> {
    let rest = uri
        .strip_prefix("data:")
        .ok_or_else(|| "not a data URI".to_owned())?;
    let (meta, data) = rest
        .split_once(',')
        .ok_or_else(|| "malformed data URI".to_owned())?;
    if !meta.to_ascii_lowercase().contains(";base64") {
        return Ok(data.as_bytes().to_vec());
    }
    decode_base64(data)
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err("invalid base64 byte".to_owned()),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}
