//! Core [`FyreEngine`] and per-tab [`FyreTabSession`] orchestrating `FyreHost` / `crane-mock`,
//! boot-frozen [`FyreElementRegistry`], [`RuneModifierParser`], Layer-2 capabilities, binary
//! font registration, 4-tier `<head>` lifecycle templates, and Rune `Tx` side-effect flushing
//! (`SPEC.md` §3–§10).

use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, RwLock};

use fyre_bridge::{
    FyreCapabilityProvider, FyreClientProfile, FyreColorScheme, FyreConnectionState, FyreCssEnv,
    FyreDiagnostic, FyreDiagnosticLog, FyreDialectManifest, FyreDialogRequest, FyreDialogResponse,
    FyreHost, FyreHostEvent, FyreInputEvent, FyreLifecyclePresentation, FyreLifecycleTemplate,
    FyreLifecycleTemplateTier, FyreMemoryPressureLevel, FyreNavigationEvent, FyreNodeId,
    FyrePresentationHint, FyreReachabilityState, FyreTabId, FyreUserPreferences,
    FyreViewportMetrics, GeometrySnapshot, LocalVmlMockHost, RenderCommit, diag_codes,
    write_json_string,
};
use rune::{ColorScheme, LiveRegion, Tx};

use crate::capabilities::{RuneCapabilityBridge, default_layer2_capabilities};
use crate::media::{FyreAssetSource, FyreFontRegistry, FyreImageLoader};
use crate::modifiers::{CustomModifierHandler, RuneModifierParser};
use crate::navigation::{
    FyreNavigationState, FyreReachabilityMonitor, FyreRestorableSessionState,
    FyreWindowCoordinator, sanitize_deep_link,
};
use crate::registry::{CustomViewRenderer, FyreElementRegistry, NativeFunctionHandler};
use crate::safe_attributes::FyreAccessibilityTree;
use crate::store::FyreNodeStore;

/// Pending Rune main-thread side effects collected while processing host/user events, drained
/// cleanly outside any engine mutex and flushed onto a live [`rune::Tx`].
#[derive(Debug, Default)]
pub struct PendingRuneSideEffects {
    pub window_title: Option<String>,
    pub color_scheme: Option<FyreColorScheme>,
    pub announcements: VecDeque<(String, LiveRegion)>,
    pub focus_dom_key: Option<String>,
    pub scroll_to_key: Option<String>,
}

impl PendingRuneSideEffects {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.window_title.is_none()
            && self.color_scheme.is_none()
            && self.announcements.is_empty()
            && self.focus_dom_key.is_none()
            && self.scroll_to_key.is_none()
    }

    pub fn flush_to_tx(&mut self, tx: &mut Tx) {
        if let Some(title) = self.window_title.take() {
            tx.set_title(title);
        }
        if let Some(scheme) = self.color_scheme.take() {
            tx.set_color_scheme(match scheme {
                FyreColorScheme::Dark => ColorScheme::Dark,
                FyreColorScheme::Light => ColorScheme::Light,
            });
        }
        while let Some((msg, live)) = self.announcements.pop_front() {
            tx.announce(msg, live);
        }
        if let Some(key) = self.focus_dom_key.take() {
            tx.focus(&key, true);
        }
        if let Some(key) = self.scroll_to_key.take() {
            tx.scroll_into_view(&key);
        }
    }
}

/// Per-tab runtime state owned by [`FyreEngine`] (`SPEC.md` §4.1).
pub struct FyreTabSession {
    pub tab_id: FyreTabId,
    pub store: FyreNodeStore,
    pub navigation: FyreNavigationState,
    pub geometry: Arc<GeometrySnapshot>,
    pub accessibility: FyreAccessibilityTree,
    pub connection_state: FyreConnectionState,
    pub active_lifecycle: Option<(FyreLifecycleTemplate, FyreLifecycleTemplateTier)>,
    pub active_lifecycle_store: Option<FyreNodeStore>,
    pub modal_background_store: Option<Arc<FyreNodeStore>>,
    pub last_failed_url: Option<String>,
    pub last_error_message: Option<String>,
    pub last_status_code: Option<u16>,
    pub title: String,
    pub visible: bool,
    pub reduced_motion: bool,
}

impl FyreTabSession {
    #[must_use]
    pub fn new(tab_id: FyreTabId, geometry: Arc<GeometrySnapshot>, reduced_motion: bool) -> Self {
        Self {
            tab_id,
            store: FyreNodeStore::new(),
            navigation: FyreNavigationState::new(),
            geometry,
            accessibility: FyreAccessibilityTree::default(),
            connection_state: FyreConnectionState::Launch,
            active_lifecycle: None,
            active_lifecycle_store: None,
            modal_background_store: None,
            last_failed_url: None,
            last_error_message: None,
            last_status_code: None,
            title: "Fyre Rune".to_owned(),
            visible: true,
            reduced_motion,
        }
    }

    #[must_use]
    pub fn has_rendered_body(&self) -> bool {
        self.store.root_id().is_some()
    }

    /// Resolves `<Text context="errorMessage|statusCode|failedURL">` inside lifecycle templates.
    #[must_use]
    pub fn resolve_lifecycle_context(&self, context_attr: &str, fallback: &str) -> String {
        match context_attr.trim() {
            "errorMessage" => self
                .last_error_message
                .clone()
                .or_else(|| match &self.connection_state {
                    FyreConnectionState::Error { message, .. } => Some(message.clone()),
                    FyreConnectionState::Disconnected { reason } => reason.clone(),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback.to_owned()),
            "statusCode" => self
                .last_status_code
                .or(match &self.connection_state {
                    FyreConnectionState::Error { status_code, .. } => *status_code,
                    _ => None,
                })
                .map_or_else(|| fallback.to_owned(), |c| c.to_string()),
            "failedURL" => self
                .last_failed_url
                .clone()
                .or_else(|| match &self.connection_state {
                    FyreConnectionState::Error { failed_url, .. } => failed_url.clone(),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback.to_owned()),
            _ => fallback.to_owned(),
        }
    }

    /// Computes effective lifecycle presentation mode (`SPEC.md` §9.4):
    /// Cold start (`!has_rendered_body`) renders full-screen (`Replace`); live sessions honor
    /// `Overlay` vs `Replace` while preserving `store`.
    #[must_use]
    pub fn effective_lifecycle_presentation(&self) -> Option<FyreLifecyclePresentation> {
        let (tpl, _) = self.active_lifecycle.as_ref()?;
        if !self.has_rendered_body() {
            return Some(FyreLifecyclePresentation::Replace);
        }
        Some(match tpl.presentation {
            FyreLifecyclePresentation::Automatic | FyreLifecyclePresentation::Overlay => {
                FyreLifecyclePresentation::Overlay
            }
            FyreLifecyclePresentation::Replace => FyreLifecyclePresentation::Replace,
        })
    }

    #[must_use]
    pub fn active_dialog(&self) -> Option<&FyreDialogRequest> {
        self.navigation.active_dialog()
    }

    #[must_use]
    pub fn restorable_state(&self) -> FyreRestorableSessionState {
        let mut st = FyreRestorableSessionState::from_navigation(&self.navigation);
        if let Some(root) = self.store.root_id()
            && let Some(scroll) = self.geometry.scroll_metrics(root)
        {
            st.scroll_offsets
                .insert("root".to_owned(), (scroll.offset_x, scroll.offset_y));
        }
        st
    }
}

/// Top-level Fyre Rune runtime engine parameterized by any [`FyreHost`] implementation
/// (defaults to `LocalVmlMockHost` backed by `crane-mock v0.3.0`).
pub struct FyreEngine<H: FyreHost = LocalVmlMockHost> {
    host: H,
    events_rx: Receiver<FyreHostEvent>,
    registry: Arc<RwLock<FyreElementRegistry>>,
    modifier_parser: Arc<RuneModifierParser>,
    capabilities: Arc<RwLock<BTreeMap<String, Arc<dyn FyreCapabilityProvider>>>>,
    capability_bridge: RuneCapabilityBridge,
    font_registry: Arc<Mutex<FyreFontRegistry>>,
    image_loader: Arc<FyreImageLoader>,
    reachability: FyreReachabilityMonitor,
    windows: FyreWindowCoordinator,
    diagnostics: FyreDiagnosticLog,
    tabs: BTreeMap<FyreTabId, FyreTabSession>,
    boot_manifest: Option<FyreDialectManifest>,
    side_effects: PendingRuneSideEffects,
    css_env: FyreCssEnv,
    started: bool,
    reduced_motion: bool,
}

impl<H: FyreHost> FyreEngine<H> {
    /// Creates a new [`FyreEngine`] with all 81 built-in Rune elements and all 4 Layer-2
    /// privacy-safe capabilities (`fyre.clipboard`, `fyre.filePicker`, `fyre.share`, `fyre.haptics`).
    #[must_use]
    pub fn new(host: H) -> Self {
        Self::with_assets(host, FyreAssetSource::new())
    }

    /// Creates a new [`FyreEngine`] preloaded with bundled showcase/app assets.
    #[must_use]
    pub fn with_assets(mut host: H, assets: FyreAssetSource) -> Self {
        let events_rx = host.subscribe_events();
        let reduced_motion = host.client_profile().reduced_motion;
        let bridge = RuneCapabilityBridge::new();
        let mut caps: BTreeMap<String, Arc<dyn FyreCapabilityProvider>> = BTreeMap::new();
        for cap in default_layer2_capabilities(&bridge) {
            host.register_capability_id(cap.capability_id());
            caps.insert(cap.capability_id().to_owned(), cap);
        }

        let capabilities = Arc::new(RwLock::new(caps));
        let registry = Arc::new(RwLock::new(FyreElementRegistry::new()));

        // Wire host capability & native-function dispatch hooks directly to engine registries.
        let cap_hook_map = Arc::clone(&capabilities);
        host.set_capability_hook(Some(Arc::new(move |cap_id, method, payload| {
            let provider = cap_hook_map
                .read()
                .ok()
                .and_then(|m| m.get(cap_id).cloned())
                .ok_or_else(|| format!("Capability '{cap_id}' is not registered"))?;
            provider.invoke(method, payload)
        })));

        let reg_hook = Arc::clone(&registry);
        host.set_native_function_hook(Some(Arc::new(move |_tab, _node, fn_name, arg_json| {
            let guard = reg_hook
                .read()
                .map_err(|_| "registry lock poisoned".to_owned())?;
            guard.invoke_native_function(fn_name, arg_json)
        })));

        Self {
            host,
            events_rx,
            registry,
            modifier_parser: Arc::new(RuneModifierParser::new()),
            capabilities,
            capability_bridge: bridge,
            font_registry: Arc::new(Mutex::new(FyreFontRegistry::new())),
            image_loader: Arc::new(FyreImageLoader::new(assets)),
            reachability: FyreReachabilityMonitor::default(),
            windows: FyreWindowCoordinator::new(),
            diagnostics: FyreDiagnosticLog::new(),
            tabs: BTreeMap::new(),
            boot_manifest: None,
            side_effects: PendingRuneSideEffects::default(),
            css_env: FyreCssEnv::default(),
            started: false,
            reduced_motion,
        }
    }

    #[must_use]
    pub const fn is_started(&self) -> bool {
        self.started
    }

    #[must_use]
    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    #[must_use]
    pub fn registry(&self) -> Arc<RwLock<FyreElementRegistry>> {
        Arc::clone(&self.registry)
    }

    #[must_use]
    pub fn modifier_parser(&self) -> Arc<RuneModifierParser> {
        Arc::clone(&self.modifier_parser)
    }

    #[must_use]
    pub fn font_registry(&self) -> Arc<Mutex<FyreFontRegistry>> {
        Arc::clone(&self.font_registry)
    }

    #[must_use]
    pub fn image_loader(&self) -> Arc<FyreImageLoader> {
        Arc::clone(&self.image_loader)
    }

    #[must_use]
    pub fn capability_bridge(&self) -> &RuneCapabilityBridge {
        &self.capability_bridge
    }

    #[must_use]
    pub fn diagnostics(&self) -> &FyreDiagnosticLog {
        &self.diagnostics
    }

    pub fn diagnostics_mut(&mut self) -> &mut FyreDiagnosticLog {
        &mut self.diagnostics
    }

    #[must_use]
    pub fn windows(&self) -> &FyreWindowCoordinator {
        &self.windows
    }

    pub fn windows_mut(&mut self) -> &mut FyreWindowCoordinator {
        &mut self.windows
    }

    #[must_use]
    pub fn reachability(&self) -> &FyreReachabilityMonitor {
        &self.reachability
    }

    #[must_use]
    pub fn boot_manifest(&self) -> Option<&FyreDialectManifest> {
        self.boot_manifest.as_ref()
    }

    /// Registers a custom Rune view tag before `engine.start()` (`SPEC.md` §3.2, §5.6).
    pub fn register_custom_view(
        &mut self,
        tag: impl Into<String>,
        observed_attributes: Option<Vec<String>>,
        renderer: CustomViewRenderer,
    ) -> Result<(), FyreDiagnostic> {
        let mut reg = self
            .registry
            .write()
            .map_err(|_| FyreDiagnostic::error(diag_codes::TAG_RESERVED, "registry poisoned"))?;
        reg.register_custom_view(tag, observed_attributes, renderer)
    }

    /// Registers a custom modifier before `engine.start()` (`SPEC.md` §7.2).
    pub fn register_custom_modifier(
        &mut self,
        name: impl Into<String>,
        allowed_tags: Option<Vec<String>>,
        handler: CustomModifierHandler,
    ) -> Result<(), FyreDiagnostic> {
        if self.started {
            return Err(FyreDiagnostic::error(
                diag_codes::TAG_RESERVED,
                "Cannot register custom modifier after engine.start() freeze",
            ));
        }
        self.modifier_parser
            .register_custom_modifier(name, allowed_tags, handler);
        Ok(())
    }

    /// Registers a native function before `engine.start()`.
    pub fn register_native_function(
        &mut self,
        name: impl Into<String>,
        handler: NativeFunctionHandler,
    ) -> Result<(), FyreDiagnostic> {
        let mut reg = self
            .registry
            .write()
            .map_err(|_| FyreDiagnostic::error(diag_codes::TAG_RESERVED, "registry poisoned"))?;
        reg.register_native_function(name, handler)
    }

    /// Registers or replaces a capability provider; capability availability remains dynamically
    /// observable even after `engine.start()` (`SPEC.md` §3.5).
    pub fn register_capability(&mut self, provider: Arc<dyn FyreCapabilityProvider>) {
        let id = provider.capability_id().to_owned();
        if let Ok(mut map) = self.capabilities.write() {
            map.insert(id.clone(), provider);
        }
        self.host.register_capability_id(&id);
    }

    /// Unregisters a capability provider dynamically (`SPEC.md` §3.5).
    pub fn unregister_capability(&mut self, capability_id: &str) -> bool {
        let removed = self
            .capabilities
            .write()
            .map(|mut m| m.remove(capability_id).is_some())
            .unwrap_or(false);
        if removed {
            self.host.unregister_capability_id(capability_id);
        }
        removed
    }

    #[must_use]
    pub fn has_capability(&self, capability_id: &str) -> bool {
        self.capabilities
            .read()
            .map(|m| m.contains_key(capability_id))
            .unwrap_or(false)
    }

    /// Invokes a registered capability provider directly by canonical ID + method.
    pub fn invoke_capability(
        &self,
        capability_id: &str,
        method: &str,
        payload_json: &str,
    ) -> Result<String, String> {
        self.host
            .invoke_capability(capability_id, method, payload_json)
    }

    /// Invokes a registered native function directly.
    pub fn invoke_native_function(
        &self,
        tab_id: FyreTabId,
        node_id: FyreNodeId,
        fn_name: &str,
        arg_json: &str,
    ) -> Result<String, String> {
        self.host
            .invoke_native_function(tab_id, node_id, fn_name, arg_json)
    }

    /// Freezes element, modifier, and native function registries, registers the truthful
    /// [`FyreDialectManifest`] and lock-free `@supports` probe on the host, and starts the engine.
    pub fn start(&mut self) -> Result<FyreDialectManifest, FyreDiagnostic> {
        let custom_mods = self.modifier_parser.custom_modifier_names();
        let cap_ids: Vec<String> = self
            .capabilities
            .read()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();

        let (manifest, dialect_caps) = {
            let mut reg = self
                .registry
                .write()
                .map_err(|_| FyreDiagnostic::error(diag_codes::TAG_RESERVED, "registry poisoned"))?;
            reg.freeze();
            let manifest = reg.build_manifest(&custom_mods, &cap_ids);
            let dialect_caps = reg.build_dialect_capabilities(custom_mods);
            (manifest, dialect_caps)
        };

        self.host.set_dialect_capabilities(dialect_caps);
        if let Err(code) = self.host.register_dialect_manifest(&manifest) {
            return Err(FyreDiagnostic::error(
                diag_codes::BRIDGE_PROTOCOL,
                format!("Host rejected DialectManifest with status {code}"),
            ));
        }
        let _ = self.host.start();
        self.boot_manifest = Some(manifest.clone());
        self.started = true;
        Ok(manifest)
    }

    /// Returns a live [`FyreDialectManifest`] reflecting dynamically registered capabilities.
    #[must_use]
    pub fn live_manifest(&self) -> FyreDialectManifest {
        let custom_mods = self.modifier_parser.custom_modifier_names();
        let cap_ids: Vec<String> = self
            .capabilities
            .read()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        self.registry
            .read()
            .map(|r| r.build_manifest(&custom_mods, &cap_ids))
            .unwrap_or_else(|_| FyreDialectManifest {
                dialect: crate::FYRE_DIALECT.to_owned(),
                content_type: crate::VML_MEDIA_TYPE.to_owned(),
                vss_media_type: crate::VSS_MEDIA_TYPE.to_owned(),
                elements: Vec::new(),
                modifiers: Vec::new(),
                native_functions: Vec::new(),
                capability_ids: cap_ids,
            })
    }

    #[must_use]
    pub fn profile(&self) -> FyreClientProfile {
        self.host.client_profile().clone()
    }

    #[must_use]
    pub fn accept_header(&self) -> String {
        self.host.client_profile().accept_header()
    }

    #[must_use]
    pub const fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Updates the client profile (GPU backend, target, scale, dark/light, reduced motion) and
    /// synchronizes the host immediately.
    pub fn update_profile(&mut self, profile: FyreClientProfile) {
        self.reduced_motion = profile.reduced_motion;
        self.side_effects.color_scheme = Some(profile.color_scheme);
        for sess in self.tabs.values_mut() {
            sess.reduced_motion = profile.reduced_motion;
        }
        self.host.sync_client_profile(profile);
        self.pump_host_events();
    }

    pub fn set_preferences(&mut self, prefs: FyreUserPreferences) {
        self.host.set_preferences(prefs);
        self.pump_host_events();
    }

    pub fn set_css_env(&mut self, tab_id: FyreTabId, env: FyreCssEnv) {
        self.css_env = env;
        self.host.set_css_env(tab_id, env);
        self.pump_host_events();
    }

    #[must_use]
    pub fn css_env(&self) -> &FyreCssEnv {
        &self.css_env
    }

    pub fn set_viewport(&mut self, tab_id: FyreTabId, metrics: FyreViewportMetrics) {
        if let Some(sess) = self.tabs.get(&tab_id) {
            sess.geometry.update_viewport(metrics);
        }
        self.host.set_viewport(tab_id, metrics);
        self.host.notify_layout_updated(tab_id);
        self.pump_host_events();
    }

    pub fn set_reachability(&mut self, state: FyreReachabilityState) {
        if self.reachability.set_state(state.clone()) {
            self.host.set_network_reachability(state);
            self.pump_host_events();
        }
    }

    pub fn notify_memory_pressure(&mut self, level: FyreMemoryPressureLevel) {
        self.host.notify_memory_pressure(level);
        self.pump_host_events();
    }

    /// Opens a new tab and optionally loads `initial_url`.
    pub fn open_tab(&mut self, initial_url: Option<&str>) -> FyreTabId {
        let tab_id = self.host.create_tab(initial_url);
        let geom = self
            .host
            .geometry_snapshot(tab_id)
            .unwrap_or_else(|| Arc::new(GeometrySnapshot::new()));
        let mut session = FyreTabSession::new(tab_id, geom, self.reduced_motion);
        if let Some(url) = initial_url {
            session.navigation.push(url, "Fyre Rune");
        }
        self.tabs.insert(tab_id, session);
        self.pump_host_events();
        tab_id
    }

    pub fn close_tab(&mut self, tab_id: FyreTabId) {
        self.host.close_tab(tab_id);
        self.tabs.remove(&tab_id);
        self.pump_host_events();
    }

    #[must_use]
    pub fn session(&self, tab_id: FyreTabId) -> Option<&FyreTabSession> {
        self.tabs.get(&tab_id)
    }

    pub fn session_mut(&mut self, tab_id: FyreTabId) -> Option<&mut FyreTabSession> {
        self.tabs.get_mut(&tab_id)
    }

    /// Navigates `tab_id` to `raw_url` after deep-link sanitization (`FYRE-NAV-003`).
    pub fn navigate(&mut self, tab_id: FyreTabId, raw_url: &str) -> bool {
        let safe_url = match sanitize_deep_link(raw_url) {
            Ok(u) => u,
            Err(diag) => {
                self.diagnostics.record(diag);
                return false;
            }
        };
        if let Some(sess) = self.tabs.get_mut(&tab_id) {
            if let Some(prev_url) = sess.navigation.current_url().map(str::to_owned)
                && !sess.store.is_empty()
            {
                sess.navigation
                    .snapshots
                    .insert(prev_url, sess.store.clone());
            }
            sess.active_lifecycle = None;
            sess.active_lifecycle_store = None;
            sess.navigation.modal = None;
            sess.modal_background_store = None;
        }
        self.host.navigate(tab_id, &safe_url);
        self.pump_host_events();
        true
    }

    pub fn go_back(&mut self, tab_id: FyreTabId) -> bool {
        let moved = self.host.go_back(tab_id);
        if moved {
            self.pump_host_events();
        }
        moved
    }

    pub fn go_forward(&mut self, tab_id: FyreTabId) -> bool {
        let moved = self.host.go_forward(tab_id);
        if moved {
            self.pump_host_events();
        }
        moved
    }

    pub fn reload(&mut self, tab_id: FyreTabId) {
        if let Some(sess) = self.tabs.get_mut(&tab_id) {
            sess.active_lifecycle = None;
            sess.active_lifecycle_store = None;
        }
        self.host.reload(tab_id);
        self.pump_host_events();
    }

    pub fn pop_to_root(&mut self, tab_id: FyreTabId) -> bool {
        let moved = self.host.pop_to_root(tab_id);
        if moved {
            self.pump_host_events();
        }
        moved
    }

    /// Dispatches a strictly unidirectional [`FyreInputEvent`] upward to `FyreHost`.
    /// Suppresses events on frozen history snapshots (`FYRE-EVT-002`).
    pub fn dispatch_input(&mut self, tab_id: FyreTabId, event: FyreInputEvent) -> bool {
        if let Some(sess) = self.tabs.get(&tab_id)
            && sess.store.frozen
        {
            self.diagnostics.record(FyreDiagnostic::warning(
                diag_codes::EVT_SUPPRESSED,
                "Suppressed input event on frozen snapshot (FYRE-EVT-002)",
            ));
            return false;
        }
        self.host.dispatch_input(tab_id, event);
        self.pump_host_events();
        true
    }

    /// Loads VML directly with a modal presentation hint (`Sheet` or `FullScreenCover`) via an
    /// isolated scratch tab so the underlying page DOM and monotonic `RenderCommit` sequence on
    /// `tab_id` stay completely intact.
    pub fn present_modal_vml(
        &mut self,
        tab_id: FyreTabId,
        hint: FyrePresentationHint,
        url: &str,
        title: &str,
        vml: &str,
    ) -> bool {
        let modal_tab = self.host.create_tab(None);
        let geom = self
            .host
            .geometry_snapshot(modal_tab)
            .unwrap_or_else(|| Arc::new(GeometrySnapshot::new()));
        self.tabs
            .insert(modal_tab, FyreTabSession::new(modal_tab, geom, self.reduced_motion));
        let ok = self.host.load_vml_with_hint(modal_tab, url, vml, hint);
        self.pump_host_events();
        let modal_store = self.tabs.remove(&modal_tab).map(|s| s.store);
        self.host.close_tab(modal_tab);
        self.pump_host_events();
        if ok
            && let Some(store) = modal_store
            && let Some(sess) = self.tabs.get_mut(&tab_id)
        {
            sess.navigation.present_modal(hint, url, title, store);
            return true;
        }
        false
    }

    /// Emits strictly upward unidirectional `"dismiss"` event for an active modal and closes it,
    /// restoring the preserved background DOM cleanly.
    pub fn dismiss_modal(&mut self, tab_id: FyreTabId, target_node: FyreNodeId) {
        let mut payload = String::from("{\"source\":\"user\"");
        if let Some(url) = self
            .tabs
            .get(&tab_id)
            .and_then(|s| s.navigation.modal.as_ref())
            .map(|m| m.url.clone())
        {
            payload.push_str(",\"url\":");
            write_json_string(&mut payload, &url);
        }
        payload.push('}');

        if let Some(sess) = self.tabs.get_mut(&tab_id) {
            sess.navigation.dismiss_modal();
            if let Some(bg) = sess.modal_background_store.take() {
                let mut restored = (*bg).clone();
                restored.frozen = false;
                sess.store = restored;
            }
        }
        self.host.dispatch_input(
            tab_id,
            FyreInputEvent::CustomEvent {
                node_id: target_node,
                name: "dismiss".to_owned(),
                detail_json: Some(payload),
            },
        );
        self.pump_host_events();
    }

    /// Responds to the head FIFO dialog and forwards the answer upward to `FyreHost`.
    pub fn resolve_dialog(
        &mut self,
        tab_id: FyreTabId,
        response: FyreDialogResponse,
    ) -> Option<FyreDialogRequest> {
        let dlg = self
            .tabs
            .get_mut(&tab_id)
            .and_then(|s| s.navigation.pop_active_dialog())?;
        let _ = self.host.respond_dialog(dlg.id, response);
        self.pump_host_events();
        Some(dlg)
    }

    /// Applies an atomic [`RenderCommit`] directly onto `tab_id` (for TCK / benchmarks / host events).
    pub fn apply_commit(
        &mut self,
        tab_id: FyreTabId,
        commit: &RenderCommit,
    ) -> Result<(), FyreDiagnostic> {
        let geom = self
            .host
            .geometry_snapshot(tab_id)
            .unwrap_or_else(|| Arc::new(GeometrySnapshot::new()));
        let reduced_motion = self.reduced_motion;
        let sess = self
            .tabs
            .entry(tab_id)
            .or_insert_with(|| FyreTabSession::new(tab_id, geom, reduced_motion));
        for diag in &commit.diagnostics {
            self.diagnostics.record(diag.clone());
        }
        match sess.store.apply_commit(commit) {
            Ok(()) => {
                sess.store.frozen = false;
                Ok(())
            }
            Err(diag) => {
                self.diagnostics.record(diag.clone());
                Err(diag)
            }
        }
    }

    /// Handles a lifecycle action button (`retry`, `reload`, `back`) triggered inside a rendered
    /// lifecycle overlay (`SPEC.md` §9.4).
    pub fn handle_lifecycle_action(&mut self, tab_id: FyreTabId, action: &str) {
        match action.trim().to_ascii_lowercase().as_str() {
            "retry" | "reload" => {
                if let Some(sess) = self.tabs.get_mut(&tab_id) {
                    sess.active_lifecycle = None;
                    sess.active_lifecycle_store = None;
                    sess.connection_state = FyreConnectionState::Connected;
                }
                self.reload(tab_id);
            }
            "back" | "dismiss" => {
                if let Some(sess) = self.tabs.get_mut(&tab_id) {
                    sess.active_lifecycle = None;
                    sess.active_lifecycle_store = None;
                    sess.connection_state = FyreConnectionState::Connected;
                }
            }
            _ => {}
        }
    }

    /// Drains all queued events emitted by [`FyreHost`] (`Commit`, `Navigation`, `DialogRequested`,
    /// `ConnectionChanged`, `LifecycleTemplateChanged`, `FontFace`, `Diagnostic`).
    pub fn pump_host_events(&mut self) {
        let mut drained = Vec::new();
        while let Ok(ev) = self.events_rx.try_recv() {
            drained.push(ev);
        }
        for ev in drained {
            match ev {
                FyreHostEvent::Commit(commit) => {
                    let tab_id = commit.tab_id;
                    let _ = self.apply_commit(tab_id, &commit);
                }
                FyreHostEvent::Navigation(nav) => match nav {
                    FyreNavigationEvent::Started { .. } => {}
                    FyreNavigationEvent::Committed {
                        tab_id,
                        url,
                        title,
                        presentation_hint,
                        ..
                    } => {
                        let resolved_title = title.unwrap_or_else(|| "Fyre Rune".to_owned());
                        if let Some(sess) = self.tabs.get_mut(&tab_id) {
                            sess.title = resolved_title.clone();
                            match presentation_hint {
                                FyrePresentationHint::Replace => {
                                    sess.navigation.replace(&url, &resolved_title);
                                }
                                FyrePresentationHint::Sheet
                                | FyrePresentationHint::FullScreenCover => {
                                    // Handled explicitly via present_modal_vml or live modal commit.
                                }
                                _ => {
                                    if sess.navigation.current_url() != Some(url.as_str()) {
                                        sess.navigation.push(&url, &resolved_title);
                                    } else {
                                        sess.navigation.update_current_title(&resolved_title);
                                    }
                                }
                            }
                            sess.connection_state = FyreConnectionState::Connected;
                            sess.active_lifecycle = None;
                            sess.active_lifecycle_store = None;
                        }
                        self.side_effects.window_title = Some(resolved_title);
                    }
                    FyreNavigationEvent::Failed {
                        tab_id,
                        url,
                        status_code,
                        message,
                        is_offline,
                    } => {
                        if let Some(sess) = self.tabs.get_mut(&tab_id) {
                            sess.last_failed_url = Some(url.clone());
                            sess.last_status_code = status_code;
                            sess.last_error_message = Some(message.clone());
                            sess.connection_state = if is_offline {
                                FyreConnectionState::Disconnected { reason: Some(message) }
                            } else {
                                FyreConnectionState::Error {
                                    status_code,
                                    message,
                                    failed_url: Some(url),
                                }
                            };
                        }
                    }
                },
                FyreHostEvent::DialogRequested(req) => {
                    if let Some(sess) = self.tabs.get_mut(&req.tab_id) {
                        sess.navigation.enqueue_dialog(req);
                    }
                }
                FyreHostEvent::ConnectionChanged { tab_id, state } => {
                    if let Some(sess) = self.tabs.get_mut(&tab_id) {
                        match &state {
                            FyreConnectionState::Error { status_code, message, failed_url } => {
                                sess.last_status_code = *status_code;
                                sess.last_error_message = Some(message.clone());
                                sess.last_failed_url = failed_url.clone();
                            }
                            FyreConnectionState::Disconnected { reason } => {
                                sess.last_error_message = reason.clone();
                            }
                            FyreConnectionState::Connected => {
                                sess.active_lifecycle = None;
                                sess.active_lifecycle_store = None;
                            }
                            _ => {}
                        }
                        sess.connection_state = state;
                    }
                }
                FyreHostEvent::LifecycleTemplateChanged { tab_id, mut active } => {
                    if let Some((ref tpl, tier)) = active
                        && tier == FyreLifecycleTemplateTier::BuiltIn
                        && let Some(cur_url) = self
                            .tabs
                            .get(&tab_id)
                            .and_then(|s| s.navigation.current_url())
                        && cur_url.starts_with('/')
                        && let Some((live_tpl, live_tier)) = self
                            .host
                            .lifecycle_templates()
                            .resolve_for_origin(cur_url, tpl.kind)
                        && live_tier != FyreLifecycleTemplateTier::BuiltIn
                    {
                        active = Some((live_tpl.clone(), live_tier));
                    }
                    if let Some(sess) = self.tabs.get_mut(&tab_id) {
                        sess.active_lifecycle_store = active
                            .as_ref()
                            .map(|(tpl, _)| FyreNodeStore::from_subtree(&tpl.root));
                        sess.active_lifecycle = active;
                    }
                }
                FyreHostEvent::FontFace { tab_id, font } => {
                    let outcome = self
                        .font_registry
                        .lock()
                        .ok()
                        .map(|mut reg| reg.ingest_font_face(&font));
                    if let Some(outcome) = outcome {
                        if let Some(diag) = outcome.diagnostic {
                            self.diagnostics.record(diag);
                        }
                        // Emit upward `"load"` or `"error"` event on non-zero `node_id` (`SPEC.md` §7.4).
                        if outcome.node_id.0 != 0 {
                            let mut payload = String::from("{\"family\":");
                            write_json_string(&mut payload, &outcome.family);
                            payload.push_str(",\"loaded\":");
                            payload.push_str(if outcome.loaded { "true}" } else { "false}" });
                            self.host.dispatch_input(
                                tab_id,
                                FyreInputEvent::CustomEvent {
                                    node_id: outcome.node_id,
                                    name: outcome.event_name.to_owned(),
                                    detail_json: Some(payload),
                                },
                            );
                        }
                    }
                }
                FyreHostEvent::Console(_) => {}
                FyreHostEvent::Diagnostic { diagnostic, .. } => {
                    self.diagnostics.record(diagnostic);
                }
            }
        }
    }

    /// Flushes all pending Rune OS side effects (binary fonts, capabilities, window title,
    /// color scheme, live announcements, focus/scroll) onto a live [`rune::Tx`].
    pub fn flush_side_effects_to_tx<S: 'static>(&mut self, tx: &mut Tx) {
        if let Ok(mut reg) = self.font_registry.lock() {
            reg.flush_to_tx(tx);
        }
        self.capability_bridge.flush_to_tx::<S>(tx);
        self.side_effects.flush_to_tx(tx);
    }

    pub fn queue_announcement(&mut self, message: impl Into<String>, live: LiveRegion) {
        self.side_effects
            .announcements
            .push_back((message.into(), live));
    }
}
