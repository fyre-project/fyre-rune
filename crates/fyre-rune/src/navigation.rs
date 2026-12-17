//! Navigation history stack (`±1024`), Sheet vs FullScreenCover modal presentation,
//! 16-entry LRU frozen DOM snapshots (`FYRE-EVT-002`), FIFO dialog queue (`alert`/`confirm`/`prompt`),
//! deep-link sanitization (`FYRE-NAV-003`), 64 KiB `FyreRestorableSessionState`, reachability
//! monitor, and multi-window coordinator (`SPEC.md` §10).

use std::collections::{BTreeMap, HashMap, VecDeque};

use fyre_bridge::{
    FyreDiagnostic, FyreDialogRequest, FyrePresentationHint, FyreReachabilityState, FyreTabId,
    JsonValue, UrlContext, diag_codes, sanitize_url, write_json_string,
};

use crate::store::FyreNodeStore;

/// Maximum navigation history depth per tab (`SPEC.md` §10.1: ±1024).
pub const MAX_HISTORY_ENTRIES: usize = 1024;
/// Maximum frozen DOM snapshots retained in the LRU cache (`SPEC.md` §10.1: 16).
pub const MAX_FROZEN_SNAPSHOTS: usize = 16;
/// Maximum serialized byte budget for [`FyreRestorableSessionState`] (`SPEC.md` §10.4: 64 KiB).
pub const MAX_SESSION_STATE_BYTES: usize = 65_536;

/// Single navigation history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub scroll_y: i32,
}

/// Distinct modal presentation kind (`SPEC.md` §10.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalPresentationKind {
    Sheet,
    FullScreenCover,
}

/// Active modal presentation overlay while preserving the background DOM underneath.
#[derive(Debug, Clone)]
pub struct ActiveModalPresentation {
    pub kind: ModalPresentationKind,
    pub url: String,
    pub title: String,
    pub store: FyreNodeStore,
}

/// Bounded 16-entry LRU cache of frozen [`FyreNodeStore`] snapshots for instant Back/Forward.
#[derive(Debug, Default)]
pub struct FrozenSnapshotCache {
    capacity: usize,
    order: VecDeque<String>,
    entries: HashMap<String, FyreNodeStore>,
}

impl FrozenSnapshotCache {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            order: VecDeque::with_capacity(capacity.min(MAX_FROZEN_SNAPSHOTS)),
            entries: HashMap::with_capacity(capacity.min(MAX_FROZEN_SNAPSHOTS)),
        }
    }

    pub fn insert(&mut self, url: String, store: FyreNodeStore) {
        let frozen = store.frozen_snapshot();
        if self.entries.contains_key(&url) {
            self.order.retain(|k| k != &url);
        } else if self.entries.len() >= self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_back(url.clone());
        self.entries.insert(url, frozen);
    }

    #[must_use]
    pub fn get(&self, url: &str) -> Option<&FyreNodeStore> {
        self.entries.get(url)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Per-tab navigation, modal, and FIFO dialog state machine.
#[derive(Debug)]
pub struct FyreNavigationState {
    pub history: Vec<HistoryEntry>,
    pub cursor: usize,
    pub modal: Option<ActiveModalPresentation>,
    pub dialog_queue: VecDeque<FyreDialogRequest>,
    pub snapshots: FrozenSnapshotCache,
}

impl Default for FyreNavigationState {
    fn default() -> Self {
        Self::new()
    }
}

impl FyreNavigationState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            history: Vec::new(),
            cursor: 0,
            modal: None,
            dialog_queue: VecDeque::new(),
            snapshots: FrozenSnapshotCache::new(MAX_FROZEN_SNAPSHOTS),
        }
    }

    #[must_use]
    pub fn current_url(&self) -> Option<&str> {
        self.history.get(self.cursor).map(|e| e.url.as_str())
    }

    #[must_use]
    pub fn current_title(&self) -> Option<&str> {
        self.history.get(self.cursor).map(|e| e.title.as_str())
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.cursor > 0 && !self.history.is_empty()
    }

    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        !self.history.is_empty() && self.cursor + 1 < self.history.len()
    }

    pub fn push(&mut self, url: impl Into<String>, title: impl Into<String>) {
        let entry = HistoryEntry {
            url: url.into(),
            title: title.into(),
            scroll_y: 0,
        };
        if !self.history.is_empty() && self.cursor + 1 < self.history.len() {
            self.history.truncate(self.cursor + 1);
        }
        if self.history.len() >= MAX_HISTORY_ENTRIES {
            let overflow = self.history.len() + 1 - MAX_HISTORY_ENTRIES;
            self.history.drain(0..overflow);
        }
        self.history.push(entry);
        self.cursor = self.history.len().saturating_sub(1);
    }

    pub fn replace(&mut self, url: impl Into<String>, title: impl Into<String>) {
        let entry = HistoryEntry {
            url: url.into(),
            title: title.into(),
            scroll_y: 0,
        };
        if let Some(slot) = self.history.get_mut(self.cursor) {
            *slot = entry;
        } else {
            self.push(entry.url, entry.title);
        }
    }

    pub fn go_back(&mut self) -> Option<&HistoryEntry> {
        if self.can_go_back() {
            self.cursor -= 1;
            self.history.get(self.cursor)
        } else {
            None
        }
    }

    pub fn go_forward(&mut self) -> Option<&HistoryEntry> {
        if self.can_go_forward() {
            self.cursor += 1;
            self.history.get(self.cursor)
        } else {
            None
        }
    }

    pub fn update_current_title(&mut self, title: impl Into<String>) {
        if let Some(slot) = self.history.get_mut(self.cursor) {
            slot.title = title.into();
        }
    }

    pub fn present_modal(
        &mut self,
        hint: FyrePresentationHint,
        url: impl Into<String>,
        title: impl Into<String>,
        store: FyreNodeStore,
    ) {
        let kind = match hint {
            FyrePresentationHint::FullScreenCover => ModalPresentationKind::FullScreenCover,
            _ => ModalPresentationKind::Sheet,
        };
        self.modal = Some(ActiveModalPresentation {
            kind,
            url: url.into(),
            title: title.into(),
            store,
        });
    }

    pub fn dismiss_modal(&mut self) -> Option<ActiveModalPresentation> {
        self.modal.take()
    }

    pub fn enqueue_dialog(&mut self, dialog: FyreDialogRequest) {
        self.dialog_queue.push_back(dialog);
    }

    #[must_use]
    pub fn active_dialog(&self) -> Option<&FyreDialogRequest> {
        self.dialog_queue.front()
    }

    pub fn pop_active_dialog(&mut self) -> Option<FyreDialogRequest> {
        self.dialog_queue.pop_front()
    }
}

/// Validates and sanitizes an external deep link (`SPEC.md` §10.3 -> `FYRE-NAV-003`).
pub fn sanitize_deep_link(raw_url: &str) -> Result<String, FyreDiagnostic> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(FyreDiagnostic::warning(
            diag_codes::NAV_ERROR,
            "Rejected empty deep link",
        ));
    }
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        return Ok(trimmed.to_owned());
    }
    match sanitize_url(trimmed, UrlContext::Navigation) {
        Ok(safe) => Ok(safe),
        Err(_) => Err(FyreDiagnostic::warning(
            diag_codes::NAV_ERROR,
            format!("Blocked unsafe deep link URL '{trimmed}'"),
        )),
    }
}

/// 64 KiB-bounded restorable session snapshot (`SPEC.md` §10.4).
#[derive(Debug, Clone, PartialEq)]
pub struct FyreRestorableSessionState {
    pub active_url: String,
    pub title: Option<String>,
    pub history_urls: Vec<String>,
    pub cursor: usize,
    pub scroll_offsets: BTreeMap<String, (f64, f64)>,
}

impl FyreRestorableSessionState {
    #[must_use]
    pub fn from_navigation(nav: &FyreNavigationState) -> Self {
        Self {
            active_url: nav.current_url().unwrap_or("/").to_owned(),
            title: nav.current_title().map(str::to_owned),
            history_urls: nav.history.iter().map(|h| h.url.clone()).collect(),
            cursor: nav.cursor,
            scroll_offsets: BTreeMap::new(),
        }
    }

    /// Serializes to compact JSON capped strictly to `<= 64 KiB` (`MAX_SESSION_STATE_BYTES`).
    pub fn to_json_bounded(&self) -> Result<String, FyreDiagnostic> {
        let mut urls = self.history_urls.clone();
        loop {
            let mut out = String::from("{\"activeUrl\":");
            write_json_string(&mut out, &self.active_url);
            if let Some(ref t) = self.title {
                out.push_str(",\"title\":");
                write_json_string(&mut out, t);
            }
            out.push_str(",\"cursor\":");
            out.push_str(&self.cursor.min(urls.len().saturating_sub(1)).to_string());
            out.push_str(",\"history\":[");
            for (idx, u) in urls.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_json_string(&mut out, u);
            }
            out.push_str("]}");
            if out.len() <= MAX_SESSION_STATE_BYTES {
                return Ok(out);
            }
            if urls.len() <= 1 {
                return Err(FyreDiagnostic::warning(
                    diag_codes::NAV_ERROR,
                    format!("Session state exceeds 64 KiB budget ({} bytes)", out.len()),
                ));
            }
            let drop_count = (urls.len() / 2).max(1);
            urls.drain(0..drop_count);
        }
    }

    /// Deserializes a previously persisted session snapshot.
    pub fn from_json(raw: &str) -> Result<Self, String> {
        if raw.len() > MAX_SESSION_STATE_BYTES {
            return Err("session state exceeds 64 KiB maximum".to_owned());
        }
        let val = JsonValue::parse(raw).map_err(|e| format!("invalid session json: {e}"))?;
        let active_url = val
            .get("activeUrl")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "missing activeUrl".to_owned())?
            .to_owned();
        let title = val.get("title").and_then(JsonValue::as_str).map(str::to_owned);
        let cursor = val
            .get("cursor")
            .and_then(JsonValue::as_f64)
            .unwrap_or(0.0)
            .max(0.0) as usize;
        let history_urls = val
            .get("history")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_else(|| vec![active_url.clone()]);
        Ok(Self {
            active_url,
            title,
            history_urls,
            cursor,
            scroll_offsets: BTreeMap::new(),
        })
    }
}

/// Tracks online/offline network reachability transitions (`SPEC.md` §10.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FyreReachabilityMonitor {
    state: FyreReachabilityState,
}

impl Default for FyreReachabilityMonitor {
    fn default() -> Self {
        Self {
            state: FyreReachabilityState {
                is_connected: true,
                is_expensive: false,
                is_constrained: false,
                interface_kind: "wifi".to_owned(),
            },
        }
    }
}

impl FyreReachabilityMonitor {
    #[must_use]
    pub fn state(&self) -> FyreReachabilityState {
        self.state.clone()
    }

    #[must_use]
    pub const fn is_online(&self) -> bool {
        self.state.is_connected
    }

    pub fn set_state(&mut self, next: FyreReachabilityState) -> bool {
        if self.state != next {
            self.state = next;
            true
        } else {
            false
        }
    }
}

/// Multi-window coordinator mapping desktop window IDs to active [`FyreTabId`]s (`SPEC.md` §10.6).
#[derive(Debug, Default)]
pub struct FyreWindowCoordinator {
    windows: HashMap<u64, Vec<FyreTabId>>,
    next_window_id: u64,
}

impl FyreWindowCoordinator {
    #[must_use]
    pub fn new() -> Self {
        Self { windows: HashMap::new(), next_window_id: 1 }
    }

    pub fn open_window(&mut self, initial_tab: FyreTabId) -> u64 {
        let id = self.next_window_id;
        self.next_window_id += 1;
        self.windows.insert(id, vec![initial_tab]);
        id
    }

    pub fn attach_tab(&mut self, window_id: u64, tab_id: FyreTabId) {
        self.windows.entry(window_id).or_default().push(tab_id);
    }

    pub fn close_window(&mut self, window_id: u64) -> Vec<FyreTabId> {
        self.windows.remove(&window_id).unwrap_or_default()
    }

    #[must_use]
    pub fn tabs_for_window(&self, window_id: u64) -> &[FyreTabId] {
        self.windows.get(&window_id).map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn window_count(&self) -> usize {
        self.windows.len()
    }
}
