//! Layer-2 privacy-safe built-in capability providers (`SPEC.md` §8.1–8.2):
//! - `fyre.clipboard` (`read`, `write`) -> wired to `rune::Tx::copy`
//! - `fyre.filePicker` (`pick` ONLY — strictly rejects `list`/`listDirectory`/`readdir`/`scan`)
//!   -> wired to `rune::Tx::open_file` / `rune::Tx::open_files`
//! - `fyre.share` (`share` — strictly `http`/`https` URLs ONLY) -> wired to `rune::Tx::share`
//! - `fyre.haptics` (`trigger` — all 7 canonical styles) -> wired to `rune::Tx::haptic`
//!
//! Privacy-sensitive capabilities (`fyre.geolocation`, `fyre.motion`, `fyre.notifications`)
//! live strictly in Layer-3 opt-in crates and are NEVER registered or linked here.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use fyre_bridge::{
    FyreCapabilityProvider, JsonValue, UrlContext, capability_ids, sanitize_url, write_json_string,
};
use rune::file_dialog::FileDialogOptions;
use rune::{Haptic, HapticOutcome, ImpactStrength, PopupAnchor, Share, Tx};

/// Canonical Tier-A Layer-2 capability identifiers (`SPEC.md` §8.2).
pub const CAP_CLIPBOARD: &str = capability_ids::CLIPBOARD;
pub const CAP_FILE_PICKER: &str = capability_ids::FILE_PICKER;
pub const CAP_SHARE: &str = capability_ids::SHARE;
pub const CAP_HAPTICS: &str = capability_ids::HAPTICS;

/// Forbidden file-system enumeration methods rejected unconditionally on `fyre.filePicker`.
const FORBIDDEN_FILE_PICKER_METHODS: &[&str] = &["list", "listDirectory", "readdir", "scan"];

/// Allowed `fyre.haptics` trigger styles (`fyre-tck/fixtures/capabilities/schemas.json`).
pub const ALLOWED_HAPTIC_STYLES: &[&str] = &[
    "light",
    "medium",
    "heavy",
    "selection",
    "success",
    "warning",
    "error",
];

/// OS side effect queued by a Layer-2 capability invocation and flushed onto `rune::Tx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuneCapabilityEffect {
    ClipboardWrite(String),
    OpenFilePicker { multiple: bool, extensions: Vec<String> },
    ShareSheet { title: Option<String>, text: Option<String>, url: Option<String> },
    Haptic(String),
}

/// Metadata for a user-selected file returned by `fyre.filePicker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFileRecord {
    pub name: String,
    pub uri: String,
    pub mime_type: Option<String>,
    pub size: Option<u64>,
}

/// Thread-safe queue bridging synchronous `FyreCapabilityProvider::invoke` calls to
/// Rune's main-thread `Tx` OS integration (`tx.copy`, `tx.open_file`, `tx.share`, `tx.haptic`).
#[derive(Debug, Default, Clone)]
pub struct RuneCapabilityBridge {
    clipboard_mirror: Arc<Mutex<Option<String>>>,
    effects: Arc<Mutex<VecDeque<RuneCapabilityEffect>>>,
    last_picked_files: Arc<Mutex<Vec<PickedFileRecord>>>,
}

impl RuneCapabilityBridge {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_effect(&self, effect: RuneCapabilityEffect) {
        if let Ok(mut q) = self.effects.lock() {
            q.push_back(effect);
        }
    }

    #[must_use]
    pub fn drain_effects(&self) -> Vec<RuneCapabilityEffect> {
        self.effects
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn set_clipboard_text(&self, text: Option<String>) {
        if let Ok(mut g) = self.clipboard_mirror.lock() {
            *g = text;
        }
    }

    #[must_use]
    pub fn clipboard_text(&self) -> Option<String> {
        self.clipboard_mirror.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_picked_files(&self, files: Vec<PickedFileRecord>) {
        if let Ok(mut g) = self.last_picked_files.lock() {
            *g = files;
        }
    }

    #[must_use]
    pub fn picked_files(&self) -> Vec<PickedFileRecord> {
        self.last_picked_files
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Flushes all queued capability effects onto a live [`rune::Tx`].
    pub fn flush_to_tx<S: 'static>(&self, tx: &mut Tx) {
        for effect in self.drain_effects() {
            match effect {
                RuneCapabilityEffect::ClipboardWrite(text) => {
                    tx.copy(text);
                }
                RuneCapabilityEffect::OpenFilePicker { multiple, extensions } => {
                    let mut opts = FileDialogOptions::default();
                    if !extensions.is_empty() {
                        let exts: Vec<&str> = extensions.iter().map(String::as_str).collect();
                        opts = opts.filter("Allowed", &exts);
                    }
                    let files_slot = Arc::clone(&self.last_picked_files);
                    if multiple {
                        tx.open_files::<S>(opts, move |_state, res, _tx| {
                            if let Ok(Some(paths)) = res {
                                let records = paths
                                    .into_iter()
                                    .map(path_to_picked_record)
                                    .collect();
                                if let Ok(mut g) = files_slot.lock() {
                                    *g = records;
                                }
                            }
                        });
                    } else {
                        tx.open_file::<S>(opts, move |_state, res, _tx| {
                            if let Ok(Some(path)) = res {
                                let rec = path_to_picked_record(path);
                                if let Ok(mut g) = files_slot.lock() {
                                    *g = vec![rec];
                                }
                            }
                        });
                    }
                }
                RuneCapabilityEffect::ShareSheet { title, text, url } => {
                    let mut share = Share::new();
                    if let Some(t) = title {
                        share = share.title(t);
                    }
                    if let Some(body) = text {
                        share = share.text(body);
                    }
                    if let Some(u) = url {
                        share = share.url(u);
                    }
                    tx.share::<S>(share, PopupAnchor::Point(0.0, 0.0), |_state, _res, _tx| {});
                }
                RuneCapabilityEffect::Haptic(style) => {
                    tx.haptic(map_haptic_style(&style));
                }
            }
        }
    }
}

fn path_to_picked_record(path: std::path::PathBuf) -> PickedFileRecord {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_owned();
    let size = std::fs::metadata(&path).ok().map(|m| m.len());
    let uri = format!("file://{}", path.to_string_lossy());
    PickedFileRecord { name, uri, mime_type: None, size }
}

/// Maps a canonical Fyre haptic style token to [`rune::Haptic`].
#[must_use]
pub fn map_haptic_style(style: &str) -> Haptic {
    match style {
        "light" => Haptic::Impact(ImpactStrength::Light),
        "medium" => Haptic::Impact(ImpactStrength::Medium),
        "heavy" => Haptic::Impact(ImpactStrength::Heavy),
        "selection" => Haptic::Selection,
        "success" => Haptic::Notify(HapticOutcome::Success),
        "warning" => Haptic::Notify(HapticOutcome::Warning),
        "error" => Haptic::Notify(HapticOutcome::Error),
        _ => Haptic::Selection,
    }
}

/// Built-in `fyre.clipboard` capability provider (`SPEC.md` §8.2).
pub struct RuneClipboardCapability {
    bridge: RuneCapabilityBridge,
}

impl RuneClipboardCapability {
    #[must_use]
    pub fn new(bridge: RuneCapabilityBridge) -> Self {
        Self { bridge }
    }
}

impl FyreCapabilityProvider for RuneClipboardCapability {
    fn capability_id(&self) -> &str {
        CAP_CLIPBOARD
    }

    fn supported_methods(&self) -> &[&str] {
        &["read", "write"]
    }

    fn invoke(&self, method: &str, payload_json: &str) -> Result<String, String> {
        match method {
            "read" => {
                let text = self.bridge.clipboard_text();
                let mut out = String::from("{\"text\":");
                match text {
                    Some(t) => write_json_string(&mut out, &t),
                    None => out.push_str("null"),
                }
                out.push('}');
                Ok(out)
            }
            "write" => {
                let parsed = JsonValue::parse(payload_json).unwrap_or(JsonValue::Null);
                let text = parsed
                    .get("text")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| "clipboard.write requires string 'text'".to_owned())?;
                self.bridge.set_clipboard_text(Some(text.to_owned()));
                self.bridge
                    .push_effect(RuneCapabilityEffect::ClipboardWrite(text.to_owned()));
                Ok("{\"ok\":true}".to_owned())
            }
            other => Err(format!("Unsupported method '{other}' for {CAP_CLIPBOARD}")),
        }
    }
}

/// Built-in `fyre.filePicker` capability provider (`SPEC.md` §8.2).
/// Strictly user-initiated picker ONLY — rejects `list`, `listDirectory`, `readdir`, `scan`.
pub struct RuneFilePickerCapability {
    bridge: RuneCapabilityBridge,
}

impl RuneFilePickerCapability {
    #[must_use]
    pub fn new(bridge: RuneCapabilityBridge) -> Self {
        Self { bridge }
    }
}

impl FyreCapabilityProvider for RuneFilePickerCapability {
    fn capability_id(&self) -> &str {
        CAP_FILE_PICKER
    }

    fn supported_methods(&self) -> &[&str] {
        &["pick"]
    }

    fn invoke(&self, method: &str, payload_json: &str) -> Result<String, String> {
        if FORBIDDEN_FILE_PICKER_METHODS
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method))
        {
            return Err(format!(
                "{{\"error\":\"forbidden_method\",\"message\":\"Directory enumeration '{method}' is prohibited on {CAP_FILE_PICKER}\"}}"
            ));
        }
        if method != "pick" {
            return Err(format!("Unsupported method '{method}' for {CAP_FILE_PICKER}"));
        }
        let parsed = JsonValue::parse(payload_json).unwrap_or(JsonValue::Null);
        let multiple = parsed
            .get("multiple")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let extensions: Vec<String> = parsed
            .get("accept")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(|s| s.trim().trim_start_matches('.').to_owned())
                    .filter(|s| !s.is_empty() && !s.contains('/'))
                    .collect()
            })
            .unwrap_or_default();

        self.bridge.push_effect(RuneCapabilityEffect::OpenFilePicker {
            multiple,
            extensions,
        });

        let files = self.bridge.picked_files();
        let cancelled = files.is_empty();
        let mut out = String::from("{\"files\":[");
        for (idx, f) in files.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            write_json_string(&mut out, &f.name);
            out.push_str(",\"uri\":");
            write_json_string(&mut out, &f.uri);
            if let Some(ref mime) = f.mime_type {
                out.push_str(",\"mimeType\":");
                write_json_string(&mut out, mime);
            }
            if let Some(size) = f.size {
                out.push_str(&format!(",\"size\":{size}"));
            }
            out.push('}');
        }
        out.push_str("],\"cancelled\":");
        out.push_str(if cancelled { "true}" } else { "false}" });
        Ok(out)
    }
}

/// Built-in `fyre.share` capability provider (`SPEC.md` §8.2).
/// Strictly permits only `http://` and `https://` URLs.
pub struct RuneShareCapability {
    bridge: RuneCapabilityBridge,
}

impl RuneShareCapability {
    #[must_use]
    pub fn new(bridge: RuneCapabilityBridge) -> Self {
        Self { bridge }
    }
}

impl FyreCapabilityProvider for RuneShareCapability {
    fn capability_id(&self) -> &str {
        CAP_SHARE
    }

    fn supported_methods(&self) -> &[&str] {
        &["share"]
    }

    fn invoke(&self, method: &str, payload_json: &str) -> Result<String, String> {
        if method != "share" {
            return Err(format!("Unsupported method '{method}' for {CAP_SHARE}"));
        }
        let parsed = JsonValue::parse(payload_json).unwrap_or(JsonValue::Null);
        let title = parsed.get("title").and_then(JsonValue::as_str).map(str::to_owned);
        let text = parsed.get("text").and_then(JsonValue::as_str).map(str::to_owned);
        let url = match parsed.get("url").and_then(JsonValue::as_str) {
            Some(raw_url) => {
                let lower = raw_url.trim().to_ascii_lowercase();
                if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                    return Err(format!(
                        "{{\"error\":\"blocked_url_scheme\",\"message\":\"fyre.share only permits http/https URLs, rejected '{raw_url}'\"}}"
                    ));
                }
                let safe = sanitize_url(raw_url, UrlContext::Navigation).map_err(|_| {
                    format!(
                        "{{\"error\":\"blocked_url_scheme\",\"message\":\"Invalid share URL '{raw_url}'\"}}"
                    )
                })?;
                Some(safe)
            }
            None => None,
        };
        if title.is_none() && text.is_none() && url.is_none() {
            return Ok("{\"shared\":false,\"cancelled\":true}".to_owned());
        }
        self.bridge
            .push_effect(RuneCapabilityEffect::ShareSheet { title, text, url });
        Ok("{\"shared\":true,\"cancelled\":false}".to_owned())
    }
}

/// Built-in `fyre.haptics` capability provider (`SPEC.md` §8.2).
pub struct RuneHapticsCapability {
    bridge: RuneCapabilityBridge,
}

impl RuneHapticsCapability {
    #[must_use]
    pub fn new(bridge: RuneCapabilityBridge) -> Self {
        Self { bridge }
    }
}

impl FyreCapabilityProvider for RuneHapticsCapability {
    fn capability_id(&self) -> &str {
        CAP_HAPTICS
    }

    fn supported_methods(&self) -> &[&str] {
        &["trigger"]
    }

    fn invoke(&self, method: &str, payload_json: &str) -> Result<String, String> {
        if method != "trigger" {
            return Err(format!("Unsupported method '{method}' for {CAP_HAPTICS}"));
        }
        let parsed = JsonValue::parse(payload_json).unwrap_or(JsonValue::Null);
        let style = parsed
            .get("style")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "haptics.trigger requires string 'style'".to_owned())?;
        if !ALLOWED_HAPTIC_STYLES.contains(&style) {
            return Err(format!(
                "Unsupported haptic style '{style}'; allowed: {}",
                ALLOWED_HAPTIC_STYLES.join(", ")
            ));
        }
        self.bridge
            .push_effect(RuneCapabilityEffect::Haptic(style.to_owned()));
        Ok("{\"ok\":true}".to_owned())
    }
}

/// Constructs all 4 canonical Layer-2 privacy-safe capabilities wired to `bridge`.
#[must_use]
pub fn default_layer2_capabilities(
    bridge: &RuneCapabilityBridge,
) -> Vec<Arc<dyn FyreCapabilityProvider>> {
    vec![
        Arc::new(RuneClipboardCapability::new(bridge.clone())),
        Arc::new(RuneFilePickerCapability::new(bridge.clone())),
        Arc::new(RuneShareCapability::new(bridge.clone())),
        Arc::new(RuneHapticsCapability::new(bridge.clone())),
    ]
}
