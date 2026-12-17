//! Interactive [`ShowcaseController`] driving all 16 canonical routes through `crane-mock`
//! and [`FyreEngine`], with incremental `RenderOp` diffs, live 3-tab syntax-highlighted Source
//! Inspector (`VML` | `rune.vss` | `tokens.vss`), live clipboard copy via `fyre.clipboard`,
//! and headless 16-route verification.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use fyre_bridge::{
    FyreColorScheme, FyreConnectionState, FyreControlState, FyreDialogKind, FyreHost,
    FyreInputEvent, FyreNodeId, FyrePresentationHint, FyreRouteResponse, LocalVmlMockHost,
    RenderOp, VSS_GENERIC_MEDIA_TYPE, write_json_string,
};
use fyre_rune::{
    CAP_CLIPBOARD, FyreAssetSource, FyreEngine, FyreRuneAppState, FyreRuneState, FyreUiAction,
    VSS_MEDIA_TYPE, rune_android_profile, rune_ios_profile, rune_linux_vulkan_profile,
    rune_macos_profile, rune_windows_dx12_profile,
};
use rune::{El, TextEdit, Tx};

use crate::fixtures::{
    ShowcaseState, route_animations, route_benchmark, route_buttons, route_collections,
    route_counter, route_desktop_native, route_forms, route_graphics, route_indicators,
    route_layout, route_lifecycle, route_media, route_navigation, route_navigation_detail,
    route_resiliency, route_typography, route_vss,
};
use crate::routes::{SHOWCASE_ROUTES, find_route};
use crate::vss_fixtures::{RUNE_VSS, TOKENS_VSS};

/// Embedded official Fyre brand SVG mark (`assets/fyre-mark.svg`).
pub const FYRE_MARK_SVG_BYTES: &[u8] = include_bytes!("../assets/fyre-mark.svg");
/// Embedded raster PNG preview asset for `/media`.
pub const FYRE_PREVIEW_PNG_BYTES: &[u8] = include_bytes!("../assets/fyre-preview.png");

/// Creates a [`FyreAssetSource`] preloaded with bundled Fyre showcase assets.
#[must_use]
pub fn showcase_asset_source() -> FyreAssetSource {
    let source = FyreAssetSource::new();
    source.register_static("fyre-mark.svg", FYRE_MARK_SVG_BYTES);
    source.register_static("fyre-preview.png", FYRE_PREVIEW_PNG_BYTES);
    source
}

/// Active tab inside the live 3-tab Source Inspector (`SPEC.md` §12.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Vml,
    RuneVss,
    TokensVss,
}

impl InspectorTab {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Vml => "VML",
            Self::RuneVss => "rune.vss",
            Self::TokensVss => "tokens.vss",
        }
    }

    #[must_use]
    pub const fn all() -> [Self; 3] {
        [Self::Vml, Self::RuneVss, Self::TokensVss]
    }
}

/// Token classification for lightweight deterministic syntax highlighting in the Source Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightTokenKind {
    Plain,
    Tag,
    Attribute,
    StringLit,
    Keyword,
    Modifier,
    Comment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub kind: HighlightTokenKind,
    pub text: String,
}

/// Tokenizes a single line of VML or VSS source into deterministic syntax-highlight spans.
#[must_use]
pub fn tokenize_source_line(line: &str, is_vml: bool) -> Vec<HighlightSpan> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("/*") || trimmed.starts_with("<!--") || trimmed.starts_with("//") {
        return vec![HighlightSpan {
            kind: HighlightTokenKind::Comment,
            text: line.to_owned(),
        }];
    }
    let mut spans = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let ch = line[i..].chars().next().unwrap();
        if ch == '"' || ch == '\'' {
            let start = i;
            let q = ch;
            i += q.len_utf8();
            while i < bytes.len() {
                let c = line[i..].chars().next().unwrap();
                i += c.len_utf8();
                if c == q {
                    break;
                }
            }
            spans.push(HighlightSpan {
                kind: HighlightTokenKind::StringLit,
                text: line[start..i].to_owned(),
            });
            continue;
        }
        if is_vml && ch == '<' {
            let start = i;
            i += 1;
            if i < bytes.len() && matches!(bytes[i], b'/' | b'!') {
                i += 1;
            }
            while i < bytes.len() {
                let c = line[i..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            spans.push(HighlightSpan {
                kind: HighlightTokenKind::Tag,
                text: line[start..i].to_owned(),
            });
            continue;
        }
        if !is_vml && ch == '@' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                let c = line[i..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || c == '-' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            spans.push(HighlightSpan {
                kind: HighlightTokenKind::Keyword,
                text: line[start..i].to_owned(),
            });
            continue;
        }
        if !is_vml && ch == '.' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                let c = line[i..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            spans.push(HighlightSpan {
                kind: HighlightTokenKind::Modifier,
                text: line[start..i].to_owned(),
            });
            continue;
        }
        if is_vml && (ch.is_ascii_alphabetic() || ch == '-') {
            let start = i;
            while i < bytes.len() {
                let c = line[i..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let next_is_eq = line[i..].starts_with('=');
            spans.push(HighlightSpan {
                kind: if next_is_eq {
                    HighlightTokenKind::Attribute
                } else {
                    HighlightTokenKind::Plain
                },
                text: line[start..i].to_owned(),
            });
            continue;
        }
        let start = i;
        i += ch.len_utf8();
        if let Some(last) = spans.last_mut()
            && last.kind == HighlightTokenKind::Plain
        {
            last.text.push_str(&line[start..i]);
        } else {
            spans.push(HighlightSpan {
                kind: HighlightTokenKind::Plain,
                text: line[start..i].to_owned(),
            });
        }
    }
    spans
}

/// Per-route verification summary returned by [`ShowcaseController::verify_all_16_routes`].
#[derive(Debug, Clone)]
pub struct RouteCheckResult {
    pub path: &'static str,
    pub title: &'static str,
    pub node_count: usize,
    pub diagnostics_count: usize,
    pub intentional_diagnostics: bool,
    pub passed: bool,
}

/// Aggregate verification report across all 16 canonical routes.
#[derive(Debug, Clone)]
pub struct ShowcaseVerificationReport {
    pub results: Vec<RouteCheckResult>,
}

impl ShowcaseVerificationReport {
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.results.len() == 16 && self.results.iter().all(|r| r.passed)
    }

    #[must_use]
    pub fn total_nodes(&self) -> usize {
        self.results.iter().map(|r| r.node_count).sum()
    }
}

/// Stateful controller managing the Fyre Rune showcase [`FyreRuneAppState`] and interactive demos.
pub struct ShowcaseController {
    pub app: FyreRuneAppState<LocalVmlMockHost>,
    pub current_path: String,
    pub state: Arc<Mutex<ShowcaseState>>,
    pub inspector_open: bool,
    pub inspector_tab: InspectorTab,
    pub copied_feedback: Option<String>,
}

impl ShowcaseController {
    /// Boots a complete 16-route Fyre Rune showcase session backed by `crane-mock v0.3.0`.
    #[must_use]
    pub fn new(initial_route: &str, color_scheme: FyreColorScheme, inspector_open: bool) -> Self {
        let mut profile = rune_macos_profile();
        profile.color_scheme = color_scheme;

        let mut host = LocalVmlMockHost::new(profile);
        host.register_stylesheet("/styles/tokens.vss", VSS_GENERIC_MEDIA_TYPE, TOKENS_VSS);
        host.register_stylesheet("/styles/rune.vss", VSS_MEDIA_TYPE, RUNE_VSS);

        let state = Arc::new(Mutex::new(ShowcaseState::default()));
        register_all_showcase_routes(&mut host, &state);
        install_showcase_input_handler(&mut host, &state);

        let mut engine = FyreEngine::with_assets(host, showcase_asset_source());

        // Register `<ExplodingDemo>` before `engine.start()` so `/resiliency` validates
        // `FYRE-VIEW-001` custom-view fault isolation while keeping the Rune frame healthy.
        let _ = engine.register_custom_view(
            "ExplodingDemo",
            None,
            Arc::new(|_ctx| {
                Err("Intentional <ExplodingDemo> failure (FYRE-VIEW-001 demo)".to_owned())
            }),
        );

        let _ = engine.start();

        let resolved_initial = find_route(initial_route)
            .map(|r| r.path)
            .unwrap_or("/counter")
            .to_owned();

        let tab_id = engine.open_tab(Some(&resolved_initial));
        let mut app = FyreRuneAppState::new(engine, tab_id);
        app.sync_text_edits_from_store();

        Self {
            app,
            current_path: resolved_initial,
            state,
            inspector_open,
            inspector_tab: InspectorTab::Vml,
            copied_feedback: None,
        }
    }

    #[must_use]
    pub fn color_scheme(&self) -> FyreColorScheme {
        self.app.engine.profile().color_scheme
    }

    pub fn set_color_scheme(&mut self, scheme: FyreColorScheme) {
        let mut prof = self.app.engine.profile();
        prof.color_scheme = scheme;
        self.app.engine.update_profile(prof);
        self.reload();
    }

    pub fn toggle_theme(&mut self) {
        let next = match self.color_scheme() {
            FyreColorScheme::Dark => FyreColorScheme::Light,
            FyreColorScheme::Light => FyreColorScheme::Dark,
        };
        self.set_color_scheme(next);
    }

    pub fn navigate(&mut self, path: &str) {
        let normalized = if path == "/device-native" { "/desktop-native" } else { path };
        self.current_path = normalized.to_owned();
        self.copied_feedback = None;
        self.app.engine.navigate(self.app.tab_id, normalized);
        self.app.sync_text_edits_from_store();
    }

    pub fn go_back(&mut self) -> bool {
        let moved = self.app.engine.go_back(self.app.tab_id);
        if moved {
            self.sync_current_path();
            self.app.sync_text_edits_from_store();
        }
        moved
    }

    pub fn go_forward(&mut self) -> bool {
        let moved = self.app.engine.go_forward(self.app.tab_id);
        if moved {
            self.sync_current_path();
            self.app.sync_text_edits_from_store();
        }
        moved
    }

    pub fn reload(&mut self) {
        self.app.engine.reload(self.app.tab_id);
        self.sync_current_path();
        self.app.sync_text_edits_from_store();
    }

    fn sync_current_path(&mut self) {
        if let Some(url) = self
            .app
            .engine
            .session(self.app.tab_id)
            .and_then(|s| s.navigation.current_url())
        {
            self.current_path = url.to_owned();
        }
    }

    /// Returns the live source text for the active 3-tab Source Inspector tab.
    #[must_use]
    pub fn active_inspector_source(&self) -> String {
        match self.inspector_tab {
            InspectorTab::Vml => self.current_route_vml(),
            InspectorTab::RuneVss => RUNE_VSS.to_owned(),
            InspectorTab::TokensVss => TOKENS_VSS.to_owned(),
        }
    }

    /// Generates the live VML text currently displayed on the active route.
    #[must_use]
    pub fn current_route_vml(&self) -> String {
        let st = self.state.lock().map(|g| g.clone()).unwrap_or_default();
        let prof = self.app.engine.profile();
        match self.current_path.as_str() {
            "/counter" => route_counter(&st),
            "/desktop-native" => route_desktop_native(&prof, &prof.accept_header()),
            "/vss" => route_vss(),
            "/typography" => route_typography(),
            "/buttons" => route_buttons(&st),
            "/forms" => route_forms(&st),
            "/indicators" => route_indicators(&st),
            "/layout" => route_layout(),
            "/collections" => route_collections(&st),
            "/graphics" => route_graphics(),
            "/animations" => route_animations(&st, prof.reduced_motion),
            "/media" => route_media(),
            "/navigation" => route_navigation(&st),
            "/navigation/detail/1" => route_navigation_detail(1),
            "/navigation/detail/2" => route_navigation_detail(2),
            "/lifecycle" => route_lifecycle(&st),
            "/resiliency" => route_resiliency(),
            "/benchmark" => route_benchmark(&st),
            _ => route_counter(&st),
        }
    }

    /// Copies the active Source Inspector buffer via the real Layer-2 `fyre.clipboard` capability.
    pub fn copy_inspector_source(&mut self, tx: &mut Tx) -> bool {
        let src = self.active_inspector_source();
        let mut payload = String::from("{\"text\":");
        write_json_string(&mut payload, &src);
        payload.push('}');
        let ok = self
            .app
            .engine
            .invoke_capability(CAP_CLIPBOARD, "write", &payload)
            .is_ok();
        if ok {
            self.app.engine.flush_side_effects_to_tx::<Self>(tx);
            self.copied_feedback = Some(format!("Copied {} ✓", self.inspector_tab.label()));
        }
        ok
    }

    /// Sweeps all 16 canonical routes end-to-end through `crane-mock` + `FyreEngine` + Rune `El`.
    #[must_use]
    pub fn verify_all_16_routes(&mut self) -> ShowcaseVerificationReport {
        let mut results = Vec::with_capacity(16);
        for route in SHOWCASE_ROUTES {
            self.navigate(route.path);
            let _tree = self.app.render_active_tab();
            let node_count = self
                .app
                .engine
                .session(self.app.tab_id)
                .map_or(0, |s| s.store.len());
            let diag_count = self.app.engine.diagnostics().entries().len();
            let passed = node_count > 0;
            results.push(RouteCheckResult {
                path: route.path,
                title: route.title,
                node_count,
                diagnostics_count: diag_count,
                intentional_diagnostics: route.intentional_diagnostics,
                passed,
            });
        }
        ShowcaseVerificationReport { results }
    }
}

impl FyreRuneState for ShowcaseController {
    fn handle_fyre_action(&mut self, action: FyreUiAction, tx: &mut Tx) {
        // Intercept special showcase navigation / modal / theme / benchmark controls cleanly
        // while still routing every VML event upward through `crane-mock`.
        if let FyreUiAction::Activate(nid) = &action
            && let Some(dom_id) = self
                .app
                .engine
                .session(self.app.tab_id)
                .and_then(|s| s.store.get(*nid))
                .and_then(|n| n.dom_id())
                .map(str::to_owned)
        {
            match dom_id.as_str() {
                "preset-metal" => {
                    let mut p = rune_macos_profile();
                    p.color_scheme = self.color_scheme();
                    self.app.engine.update_profile(p);
                    self.reload();
                    self.app.engine.flush_side_effects_to_tx::<Self>(tx);
                    tx.instant();
                    return;
                }
                "preset-vulkan" => {
                    let mut p = rune_linux_vulkan_profile();
                    p.color_scheme = self.color_scheme();
                    self.app.engine.update_profile(p);
                    self.reload();
                    self.app.engine.flush_side_effects_to_tx::<Self>(tx);
                    tx.instant();
                    return;
                }
                "preset-dx12" => {
                    let mut p = rune_windows_dx12_profile();
                    p.color_scheme = self.color_scheme();
                    self.app.engine.update_profile(p);
                    self.reload();
                    self.app.engine.flush_side_effects_to_tx::<Self>(tx);
                    tx.instant();
                    return;
                }
                "preset-ios" => {
                    let mut p = rune_ios_profile();
                    p.color_scheme = self.color_scheme();
                    self.app.engine.update_profile(p);
                    self.reload();
                    self.app.engine.flush_side_effects_to_tx::<Self>(tx);
                    tx.instant();
                    return;
                }
                "preset-android" => {
                    let mut p = rune_android_profile();
                    p.color_scheme = self.color_scheme();
                    self.app.engine.update_profile(p);
                    self.reload();
                    self.app.engine.flush_side_effects_to_tx::<Self>(tx);
                    tx.instant();
                    return;
                }
                "preset-toggle-theme" => {
                    self.toggle_theme();
                    self.app.engine.flush_side_effects_to_tx::<Self>(tx);
                    tx.instant();
                    return;
                }
                "btn-toggle-reduced-motion" => {
                    let mut p = self.app.engine.profile();
                    p.reduced_motion = !p.reduced_motion;
                    let rm = p.reduced_motion;
                    self.app.engine.update_profile(p);
                    let rm_label = if rm {
                        "Reduced Motion ACTIVE (instant snap, 0ms spring bypass)"
                    } else {
                        "Full Motion enabled (analytic Rune Spring physics)"
                    };
                    let spinner_label = if rm {
                        "Reduced Motion Active (0ms snap)"
                    } else {
                        "Active Spring Motion"
                    };
                    let mut ops = Vec::new();
                    if let Some(store) = host_store_snapshot(self.app.engine.host(), self.app.tab_id) {
                        push_set_text_by_id(&store, "anim-rm-label", rm_label, &mut ops);
                        push_set_attr_by_id(&store, "anim-spinner", "label", spinner_label, &mut ops);
                    }
                    if ops.is_empty() {
                        self.reload();
                    } else {
                        let _ = self.app.engine.host_mut().emit_ops(self.app.tab_id, ops);
                        self.app.engine.pump_host_events();
                    }
                    return;
                }
                "nav-push-detail1" => {
                    self.navigate("/navigation/detail/1");
                    tx.instant();
                    return;
                }
                "nav-push-detail2" => {
                    self.navigate("/navigation/detail/2");
                    tx.instant();
                    return;
                }
                "nav-go-back" => {
                    self.go_back();
                    tx.instant();
                    return;
                }
                "nav-pop-root" => {
                    let _ = self.app.engine.pop_to_root(self.app.tab_id);
                    self.sync_current_path();
                    tx.instant();
                    return;
                }
                "nav-open-sheet" => {
                    let vml = r#"<!doctype rune+vml><vml><head><title>Rune Sheet Modal</title><link rel="stylesheet" href="/styles/rune.vss" type="text/rune+vss" /></head><body><VStack style=".gap(12)"><Heading level="2">Native Sheet Presentation</Heading><Text class="muted">Background DOM stays intact and emits unidirectional "dismiss" on close.</Text></VStack></body></vml>"#;
                    self.app.engine.present_modal_vml(
                        self.app.tab_id,
                        FyrePresentationHint::Sheet,
                        "/navigation/sheet",
                        "Sheet Presentation",
                        vml,
                    );
                    return;
                }
                "nav-open-cover" => {
                    let vml = r#"<!doctype rune+vml><vml><head><title>FullScreenCover</title><link rel="stylesheet" href="/styles/rune.vss" type="text/rune+vss" /></head><body><VStack style=".gap(12)"><Heading level="2">FullScreenCover Presentation</Heading><Text class="muted">Distinct full-window modal presentation with unidirectional dismissal.</Text></VStack></body></vml>"#;
                    self.app.engine.present_modal_vml(
                        self.app.tab_id,
                        FyrePresentationHint::FullScreenCover,
                        "/navigation/cover",
                        "FullScreenCover",
                        vml,
                    );
                    return;
                }
                "dlg-alert" => {
                    let _ = self.app.engine.host_mut().request_dialog(
                        self.app.tab_id,
                        FyreDialogKind::Alert("Fyre Rune FIFO Alert queued cleanly.".to_owned()),
                    );
                    self.app.engine.pump_host_events();
                    return;
                }
                "dlg-confirm" => {
                    let _ = self.app.engine.host_mut().request_dialog(
                        self.app.tab_id,
                        FyreDialogKind::Confirm("Confirm Metal shader pipeline flush?".to_owned()),
                    );
                    self.app.engine.pump_host_events();
                    return;
                }
                "dlg-prompt" => {
                    let _ = self.app.engine.host_mut().request_dialog(
                        self.app.tab_id,
                        FyreDialogKind::Prompt {
                            message: "Enter tag name for snapshot:".to_owned(),
                            default_text: "v1.2.0".to_owned(),
                        },
                    );
                    self.app.prompt_edit = TextEdit::new("v1.2.0");
                    self.app.engine.pump_host_events();
                    return;
                }
                "lc-disconnect" => {
                    let msg = "Disconnected (Overlay) · Underlying DOM preserved".to_owned();
                    if let Ok(mut st) = self.state.lock() {
                        st.lifecycle_status = msg.clone();
                    }
                    emit_text_update_on_host(self.app.engine.host_mut(), self.app.tab_id, "lc-status", &msg);
                    self.app.engine.host_mut().simulate_connection_state(
                        self.app.tab_id,
                        FyreConnectionState::Disconnected {
                            reason: Some("Simulated network drop (Overlay mode)".to_owned()),
                        },
                    );
                    self.app.engine.pump_host_events();
                    return;
                }
                "lc-error-503" => {
                    let msg = "Error 503 (Replace) · Full-view recovery template active".to_owned();
                    if let Ok(mut st) = self.state.lock() {
                        st.lifecycle_status = msg.clone();
                    }
                    emit_text_update_on_host(self.app.engine.host_mut(), self.app.tab_id, "lc-status", &msg);
                    self.app.engine.host_mut().simulate_connection_state(
                        self.app.tab_id,
                        FyreConnectionState::Error {
                            status_code: Some(503),
                            message: "Simulated 503 Service Unavailable (Replace mode)".to_owned(),
                            failed_url: Some("/lifecycle".to_owned()),
                        },
                    );
                    self.app.engine.pump_host_events();
                    return;
                }
                "lc-online" => {
                    let msg = "Online · Connected to origin (all templates cleared)".to_owned();
                    if let Ok(mut st) = self.state.lock() {
                        st.lifecycle_status = msg.clone();
                    }
                    self.app
                        .engine
                        .host_mut()
                        .simulate_connection_state(self.app.tab_id, FyreConnectionState::Connected);
                    emit_text_update_on_host(self.app.engine.host_mut(), self.app.tab_id, "lc-status", &msg);
                    self.app.engine.pump_host_events();
                    return;
                }
                _ => {}
            }
        }

        if let FyreUiAction::Navigate(ref path) = action {
            self.navigate(path);
            tx.instant();
            return;
        }
        if let FyreUiAction::LifecycleAction(ref act) = action {
            let msg = format!("Online · Recovered via lifecycle action '{act}'");
            if let Ok(mut st) = self.state.lock() {
                st.lifecycle_status = msg.clone();
            }
            self.app.handle_fyre_action(action, tx);
            emit_text_update_on_host(self.app.engine.host_mut(), self.app.tab_id, "lc-status", &msg);
            self.app.engine.pump_host_events();
            self.sync_current_path();
            return;
        }
        if let FyreUiAction::ResolveDialog(ref resp) = action {
            let status = format!("Last dialog response: {resp:?}");
            if let Ok(mut st) = self.state.lock() {
                st.dialog_status = status.clone();
            }
            self.app.handle_fyre_action(action, tx);
            if self.current_path == "/navigation" {
                emit_text_update_on_host(self.app.engine.host_mut(), self.app.tab_id, "dlg-status", &status);
                self.app.engine.pump_host_events();
            }
            return;
        }
        self.app.handle_fyre_action(action, tx);
        self.sync_current_path();
    }

    fn text_edit_mut(&mut self, node_id: FyreNodeId, initial: &str, secure: bool) -> &mut TextEdit {
        self.app.text_edit_mut(node_id, initial, secure)
    }

    fn text_edit_ref(&self, node_id: FyreNodeId) -> Option<&TextEdit> {
        self.app.text_edit_ref(node_id)
    }

    fn prompt_edit_mut(&mut self) -> &mut TextEdit {
        &mut self.app.prompt_edit
    }

    fn virtual_row_key(&self, list_id: FyreNodeId, row_index: usize) -> String {
        self.app.virtual_row_key(list_id, row_index)
    }

    fn build_virtual_row(&self, list_id: FyreNodeId, row_index: usize) -> El {
        self.app.build_virtual_row_for::<Self>(list_id, row_index)
    }
}

fn register_all_showcase_routes(host: &mut LocalVmlMockHost, state: &Arc<Mutex<ShowcaseState>>) {
    let s = Arc::clone(state);
    host.register_route("/counter", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_counter(&s.lock().unwrap()))
    });
    host.register_route("/desktop-native", move |prof, accept| {
        FyreRouteResponse::vml_for_dialect("rune", route_desktop_native(prof, accept))
    });
    host.register_route("/device-native", move |prof, accept| {
        FyreRouteResponse::vml_for_dialect("rune", route_desktop_native(prof, accept))
    });
    host.register_route("/vss", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_vss())
    });
    host.register_route("/typography", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_typography())
    });
    let s = Arc::clone(state);
    host.register_route("/buttons", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_buttons(&s.lock().unwrap()))
    });
    let s = Arc::clone(state);
    host.register_route("/forms", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_forms(&s.lock().unwrap()))
    });
    let s = Arc::clone(state);
    host.register_route("/indicators", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_indicators(&s.lock().unwrap()))
    });
    host.register_route("/layout", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_layout())
    });
    let s = Arc::clone(state);
    host.register_route("/collections", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_collections(&s.lock().unwrap()))
    });
    host.register_route("/graphics", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_graphics())
    });
    let s = Arc::clone(state);
    host.register_route("/animations", move |prof, _| {
        FyreRouteResponse::vml_for_dialect(
            "rune",
            route_animations(&s.lock().unwrap(), prof.reduced_motion),
        )
    });
    host.register_route("/media", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_media())
    });
    let s = Arc::clone(state);
    host.register_route("/navigation", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_navigation(&s.lock().unwrap()))
    });
    host.register_route("/navigation/detail/1", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_navigation_detail(1))
    });
    host.register_route("/navigation/detail/2", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_navigation_detail(2))
    });
    let s = Arc::clone(state);
    host.register_route("/lifecycle", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_lifecycle(&s.lock().unwrap()))
    });
    host.register_route("/resiliency", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_resiliency())
    });
    let s = Arc::clone(state);
    host.register_route("/benchmark", move |_, _| {
        FyreRouteResponse::vml_for_dialect("rune", route_benchmark(&s.lock().unwrap()))
    });
}

fn host_store_snapshot(
    host_ref: &LocalVmlMockHost,
    tab_id: fyre_bridge::FyreTabId,
) -> Option<fyre_rune::FyreNodeStore> {
    host_ref
        .node_snapshot(tab_id)
        .map(|snap| fyre_rune::FyreNodeStore::from_subtree(&snap))
}

fn dom_id_in_host(
    host_ref: &LocalVmlMockHost,
    tab_id: fyre_bridge::FyreTabId,
    node_id: FyreNodeId,
) -> Option<String> {
    let store = host_store_snapshot(host_ref, tab_id)?;
    store.get(node_id).and_then(|n| n.dom_id()).map(str::to_owned)
}

fn install_showcase_input_handler(host: &mut LocalVmlMockHost, state: &Arc<Mutex<ShowcaseState>>) {
    let s = Arc::clone(state);
    host.on_input(move |host_ref, tab_id, event| match event {
        FyreInputEvent::Activate { node_id } => {
            let Some(dom_id) = dom_id_in_host(host_ref, tab_id, *node_id) else {
                return;
            };
            let mut st = s.lock().unwrap();
            match dom_id.as_str() {
                "btn-inc" => {
                    st.counter += 1;
                    st.last_action = format!("Incremented to {}", st.counter);
                    apply_counter_diff(host_ref, tab_id, &st);
                }
                "btn-dec" => {
                    st.counter -= 1;
                    st.last_action = format!("Decremented to {}", st.counter);
                    apply_counter_diff(host_ref, tab_id, &st);
                }
                "btn-inc10" => {
                    st.counter += 10;
                    st.last_action = format!("Burst +10 -> {}", st.counter);
                    apply_counter_diff(host_ref, tab_id, &st);
                }
                "btn-reset" => {
                    st.counter = 0;
                    st.last_action = "Counter reset to 0".to_owned();
                    apply_counter_diff(host_ref, tab_id, &st);
                }
                "btn-primary-demo" | "btn-secondary-demo" | "btn-ghost-demo"
                | "btn-destructive-demo" => {
                    st.last_action = format!("Activated button #{dom_id}");
                    let mut ops = Vec::new();
                    if let Some(store) = host_store_snapshot(host_ref, tab_id) {
                        push_set_text_by_id(&store, "button-last-action", &st.last_action, &mut ops);
                    }
                    if ops.is_empty() {
                        let vml = route_buttons(&st);
                        host_ref.load_vml(tab_id, "/buttons", &vml);
                    } else {
                        let _ = host_ref.emit_ops(tab_id, ops);
                    }
                }
                "btn-progress-step" => {
                    st.progress_value = (st.progress_value + 0.1).min(1.0);
                    apply_indicators_diff(host_ref, tab_id, &st);
                }
                "btn-progress-reset" => {
                    st.progress_value = 0.0;
                    apply_indicators_diff(host_ref, tab_id, &st);
                }
                "btn-anim-toggle" => {
                    st.animation_expanded = !st.animation_expanded;
                    let box_style = if st.animation_expanded {
                        ".size(360, 76) .background(#ff5a1f) .cornerRadius(16) .padding(14) .shadow(lg) .motion(bouncy)"
                    } else {
                        ".size(220, 54) .background(#0369a1) .cornerRadius(8) .padding(10) .shadow(sm) .motion(snappy)"
                    };
                    let state_txt = if st.animation_expanded {
                        "Expanded Spring Surface (360×76)"
                    } else {
                        "Compact Surface (220×54)"
                    };
                    let mut ops = Vec::new();
                    if let Some(store) = host_store_snapshot(host_ref, tab_id) {
                        push_set_attr_by_id(&store, "anim-target", "style", box_style, &mut ops);
                        push_set_text_by_id(&store, "anim-target-label", state_txt, &mut ops);
                    }
                    if ops.is_empty() {
                        let rm = host_ref.client_profile().reduced_motion;
                        let vml = route_animations(&st, rm);
                        host_ref.load_vml(tab_id, "/animations", &vml);
                    } else {
                        let _ = host_ref.emit_ops(tab_id, ops);
                    }
                }
                "btn-run-bench" => {
                    let t0 = Instant::now();
                    let mut ops = Vec::with_capacity(210);
                    let base_tick = st.bench_ops_applied;
                    if let Some(store) = host_store_snapshot(host_ref, tab_id) {
                        for i in 0..200usize {
                            let cell_idx = i % 8;
                            let cell_id = format!("bench-cell-{cell_idx}");
                            let tick = base_tick + i + 1;
                            if let Some(nid) = store.find_by_dom_id(&cell_id) {
                                ops.push(RenderOp::SetAttribute {
                                    node_id: nid,
                                    name: "data-tick".to_owned(),
                                    value: tick.to_string(),
                                });
                            }
                            st.bench_cell_ticks[cell_idx] = tick;
                        }
                        let applied = ops.len();
                        let _ = host_ref.emit_ops(tab_id, ops);
                        st.bench_last_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
                        st.bench_ops_applied += applied;

                        let mut ui_ops = Vec::with_capacity(10);
                        for cell_idx in 0..8usize {
                            let cell_id = format!("bench-cell-{cell_idx}");
                            let label = format!(
                                "Cell {cell_idx:02} · tick {}",
                                st.bench_cell_ticks[cell_idx]
                            );
                            push_set_text_by_id(&store, &cell_id, &label, &mut ui_ops);
                        }
                        push_set_text_by_id(
                            &store,
                            "bench-latency",
                            &format!("{:.1} µs", st.bench_last_us),
                            &mut ui_ops,
                        );
                        push_set_text_by_id(
                            &store,
                            "bench-ops",
                            &format!("Total benchmark ops applied: {}", st.bench_ops_applied),
                            &mut ui_ops,
                        );
                        if !ui_ops.is_empty() {
                            let _ = host_ref.emit_ops(tab_id, ui_ops);
                        }
                    } else {
                        let vml = route_benchmark(&st);
                        host_ref.load_vml(tab_id, "/benchmark", &vml);
                    }
                }
                _ => {}
            }
        }
        FyreInputEvent::EditControl { node_id, state: ctrl, edit_revision } => {
            let Some(store) = host_store_snapshot(host_ref, tab_id) else {
                return;
            };
            let Some(dom_id) = store.get(*node_id).and_then(|n| n.dom_id()).map(str::to_owned) else {
                return;
            };
            let mut st = s.lock().unwrap();
            let mut ops = Vec::new();
            let is_radio = matches!(dom_id.as_str(), "form-radio-high" | "form-radio-ultra");
            if !is_radio {
                // Always echo authoritative SetControlState with `acknowledged_edit_revision`!
                ops.push(RenderOp::SetControlState {
                    node_id: *node_id,
                    state: ctrl.clone(),
                    acknowledged_edit_revision: *edit_revision,
                });
            }
            match (dom_id.as_str(), ctrl.clone()) {
                ("form-name", FyreControlState::Text { value, .. }) => st.name_input = value,
                ("form-secret", FyreControlState::Text { value, .. }) => st.password_input = value,
                ("form-notes", FyreControlState::Text { value, .. }) => st.notes_input = value,
                ("form-checkbox", FyreControlState::Checked(v)) => {
                    st.checkbox_diagnostics = v;
                    push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                }
                ("form-toggle", FyreControlState::Checked(v)) => {
                    st.toggle_metal_sync = v;
                    push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                }
                ("form-switch", FyreControlState::Checked(v)) => {
                    st.switch_gpu_vsync = v;
                    push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                }
                ("form-radio-high" | "form-radio-ultra", FyreControlState::Selection(vals)) => {
                    if let Some(v) = vals.first() {
                        st.radio_quality = v.clone();
                        if let Some(high_id) = store.find_by_dom_id("form-radio-high") {
                            ops.push(RenderOp::SetControlState {
                                node_id: high_id,
                                state: FyreControlState::Checked(v == "high"),
                                acknowledged_edit_revision: if high_id == *node_id { *edit_revision } else { 0 },
                            });
                        }
                        if let Some(ultra_id) = store.find_by_dom_id("form-radio-ultra") {
                            ops.push(RenderOp::SetControlState {
                                node_id: ultra_id,
                                state: FyreControlState::Checked(v == "ultra"),
                                acknowledged_edit_revision: if ultra_id == *node_id { *edit_revision } else { 0 },
                            });
                        }
                        push_set_text_by_id(
                            &store,
                            "form-radio-status",
                            &format!("Active quality: {}", st.radio_quality),
                            &mut ops,
                        );
                        push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                    }
                }
                ("form-slider", FyreControlState::Numeric { value, .. }) => {
                    st.slider_blur = value;
                    let pct = (value * 100.0).round() as i64;
                    push_set_attr_by_id(
                        &store,
                        "form-slider-field",
                        "label",
                        &format!("Surface Blur ({pct}%)"),
                        &mut ops,
                    );
                    push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                }
                ("form-stepper", FyreControlState::Numeric { value, .. }) => {
                    st.stepper_columns = value.round() as i64;
                    push_set_attr_by_id(
                        &store,
                        "form-stepper-field",
                        "label",
                        &format!("Grid Columns ({})", st.stepper_columns),
                        &mut ops,
                    );
                    push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                }
                ("form-picker", FyreControlState::Selection(vals)) => {
                    if let Some(v) = vals.first() {
                        st.picker_backend = v.clone();
                        push_set_attr_by_id(
                            &store,
                            "form-picker-field",
                            "label",
                            &format!("Preferred GPU ({})", st.picker_backend),
                            &mut ops,
                        );
                        push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                    }
                }
                ("form-color", FyreControlState::Color(hex)) => {
                    st.accent_color = hex.clone();
                    push_set_attr_by_id(&store, "form-color", "value", &hex, &mut ops);
                    push_set_attr_by_id(
                        &store,
                        "form-color-field",
                        "label",
                        &format!("Accent Swatch ({hex})"),
                        &mut ops,
                    );
                    push_set_attr_by_id(
                        &store,
                        "form-accent-badge",
                        "style",
                        &format!(".background({hex}) .foregroundStyle(#ffffff)"),
                        &mut ops,
                    );
                    push_set_text_by_id(
                        &store,
                        "form-accent-badge",
                        &format!("Accent: {hex}"),
                        &mut ops,
                    );
                    push_set_text_by_id(&store, "form-live-summary", &st.form_summary(), &mut ops);
                }
                ("collections-tabs", FyreControlState::Selection(vals)) => {
                    if let Some(v) = vals.first()
                        && let Ok(idx) = v.parse::<usize>()
                    {
                        st.active_tab = idx;
                        push_set_attr_by_id(&store, "collections-tabs", "selected", v, &mut ops);
                        push_set_attr_by_id(&store, "collections-tabs", "value", v, &mut ops);
                    }
                }
                ("collections-disclosure", FyreControlState::Checked(v)) => {
                    st.disclosure_expanded = v;
                    let b = if v { "true" } else { "false" };
                    push_set_attr_by_id(&store, "collections-disclosure", "expanded", b, &mut ops);
                    push_set_attr_by_id(&store, "collections-disclosure", "isExpanded", b, &mut ops);
                }
                _ => {}
            }
            if !ops.is_empty() {
                let _ = host_ref.emit_ops(tab_id, ops);
            }
        }
        _ => {}
    });
}

fn push_set_text_by_id(
    store: &fyre_rune::FyreNodeStore,
    dom_id: &str,
    new_text: &str,
    ops: &mut Vec<RenderOp>,
) {
    if let Some(el_id) = store.find_by_dom_id(dom_id)
        && let Some(el_node) = store.get(el_id)
        && let Some(&txt_id) = el_node
            .children
            .iter()
            .find(|&&cid| store.get(cid).is_some_and(|c| c.kind == fyre_bridge::FyreNodeKind::Text))
    {
        ops.push(RenderOp::SetText {
            node_id: txt_id,
            text: new_text.to_owned(),
        });
    }
}

fn push_set_attr_by_id(
    store: &fyre_rune::FyreNodeStore,
    dom_id: &str,
    attr_name: &str,
    attr_val: &str,
    ops: &mut Vec<RenderOp>,
) {
    if let Some(el_id) = store.find_by_dom_id(dom_id) {
        ops.push(RenderOp::SetAttribute {
            node_id: el_id,
            name: attr_name.to_owned(),
            value: attr_val.to_owned(),
        });
    }
}

fn emit_text_update_on_host(
    host_ref: &mut LocalVmlMockHost,
    tab_id: fyre_bridge::FyreTabId,
    dom_id: &str,
    new_text: &str,
) {
    if let Some(store) = host_store_snapshot(host_ref, tab_id) {
        let mut ops = Vec::new();
        push_set_text_by_id(&store, dom_id, new_text, &mut ops);
        if !ops.is_empty() {
            let _ = host_ref.emit_ops(tab_id, ops);
        }
    }
}

fn apply_indicators_diff(
    host_ref: &mut LocalVmlMockHost,
    tab_id: fyre_bridge::FyreTabId,
    st: &ShowcaseState,
) {
    let pct = (st.progress_value * 100.0).round() as i64;
    let val_str = format!("{:.2}", st.progress_value);
    let mut ops = Vec::new();
    if let Some(store) = host_store_snapshot(host_ref, tab_id) {
        push_set_text_by_id(
            &store,
            "indicator-heading",
            &format!("Shader Pipeline Warmup ({pct}%)"),
            &mut ops,
        );
        if let Some(pid) = store.find_by_dom_id("indicator-progress") {
            ops.push(RenderOp::SetControlState {
                node_id: pid,
                state: FyreControlState::Numeric {
                    value: st.progress_value,
                    min: Some(0.0),
                    max: Some(1.0),
                    step: Some(0.1),
                },
                acknowledged_edit_revision: 0,
            });
            ops.push(RenderOp::SetAttribute {
                node_id: pid,
                name: "value".to_owned(),
                value: val_str.clone(),
            });
            ops.push(RenderOp::SetAttribute {
                node_id: pid,
                name: "aria-valuenow".to_owned(),
                value: pct.to_string(),
            });
        }
        if let Some(gid) = store.find_by_dom_id("indicator-gauge") {
            ops.push(RenderOp::SetControlState {
                node_id: gid,
                state: FyreControlState::Numeric {
                    value: st.progress_value,
                    min: Some(0.0),
                    max: Some(1.0),
                    step: None,
                },
                acknowledged_edit_revision: 0,
            });
            ops.push(RenderOp::SetAttribute {
                node_id: gid,
                name: "value".to_owned(),
                value: val_str,
            });
        }
        push_set_text_by_id(
            &store,
            "indicator-live-status",
            &format!("Live status: {pct}% compiled"),
            &mut ops,
        );
    }
    if ops.is_empty() {
        let vml = route_indicators(st);
        host_ref.load_vml(tab_id, "/indicators", &vml);
    } else {
        let _ = host_ref.emit_ops(tab_id, ops);
    }
}

fn apply_counter_diff(
    host_ref: &mut LocalVmlMockHost,
    tab_id: fyre_bridge::FyreTabId,
    st: &ShowcaseState,
) {
    let mut ops = Vec::new();
    if let Some(store) = host_store_snapshot(host_ref, tab_id) {
        push_set_text_by_id(&store, "counter-value", &st.counter.to_string(), &mut ops);
        push_set_text_by_id(&store, "counter-status", &st.last_action, &mut ops);
    }
    if ops.is_empty() {
        let vml = route_counter(st);
        host_ref.load_vml(tab_id, "/counter", &vml);
    } else {
        let _ = host_ref.emit_ops(tab_id, ops);
    }
}
