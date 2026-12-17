//! Pure composable iterative Rune `El` tree renderer for all 81 built-in PascalCase Rune VML
//! elements, custom fault-isolated views (`FYRE-VIEW-001`), transparent unknown-tag fallbacks
//! (`FYRE-TAG-001`/`002`), virtualized `List`/`LazyVStack` via `El::virtual_rows` (O(visible)),
//! unidirectional `TextEdit` inputs emitting `EditControl` with monotonic `edit_revision` and
//! UTF-16 selection offsets, real `Shape`/`Path` GPU graphics, `Pixels` raster/SVG media,
//! `rune_kit::Markdown`, 14-attribute WAI-ARIA mapping, 4-tier lifecycle overlays, modals,
//! FIFO dialogs, and live `GeometrySnapshot` synchronization (`SPEC.md` §5, §9, §10).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fyre_bridge::{
    FyreColorScheme, FyreControlState, FyreDiagnostic, FyreDialogKind, FyreDialogResponse,
    FyreHost, FyreInputEvent, FyreLifecyclePresentation, FyreNodeId, FyreNodeKind, FyreRect,
    FyreScrollMetrics, FyreTabId, FyreViewportMetrics, LocalVmlMockHost, diag_codes,
};
use rune::el::{Cursor, GridTrack, GrowthSpec, ScrollSpec};
use rune::{
    Color, Drag, El, Family, Icon, LineCap, LoopSpec, Path, Phase, Runtime, Shape, Spring,
    SurfaceFit, TextEdit, TextStyle, Transition, Tx, canvas, col, el, icon, row, rule, spacer,
    text, text_input,
};
use rune_kit::{Kit, Markdown};

static SPINNER_RING: Icon = Icon {
    name: "fyre-spinner-ring",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="2" fill="none"/>"#,
};

static SPINNER_ARC: Icon = Icon {
    name: "fyre-spinner-arc",
    view: 16.0,
    body: r#"<path d="M8 2A6 6 0 0 1 13.258 10.89" stroke="currentColor" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
};

use crate::engine::FyreEngine;
use crate::media::{AsyncImagePhase, FyreImageLoader, LoadedImage};
use crate::modifiers::{RuneModifierParser, RuneResolvedStyle, parse_color_str};
use crate::navigation::ModalPresentationKind;
use crate::registry::{CustomViewContext, FyreElementRegistry, TagLookupResult};
use crate::safe_attributes::{
    FyreAccessibilityNode, FyreAccessibilityTree, SafeAttributes, apply_aria_to_el,
};
use crate::store::{
    FyreNode, FyreNodeStore, FyreTextDraftState, byte_offset_to_utf16, utf16_to_byte_offset,
};

/// Structural limit for `<Table>` columns (`SPEC.md` §5.4 / `FYRE-VIEW-002`).
pub const MAX_TABLE_COLUMNS: usize = 16;

/// Maximum nested Rune `El` container depth emitted before flattening deeper descendants
/// iteratively (`FYRE-VIEW-002`). Keeps Rune's layout/paint/drop traversal strictly safe
/// even on 2,000+ deep VML trees on a 1 MiB thread stack in Debug builds.
pub const MAX_RUNE_RENDER_DEPTH: usize = 64;

/// Live virtualization counters tracked per `<List>` / `<LazyVStack>` (`O(visible_rows)`).
#[derive(Debug, Default)]
pub struct VirtualListStats {
    pub total_rows: AtomicUsize,
    pub mounted_rows_this_frame: AtomicUsize,
    pub cumulative_mounted_rows: AtomicUsize,
}

impl VirtualListStats {
    #[must_use]
    pub fn total_rows(&self) -> usize {
        self.total_rows.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn mounted_rows_this_frame(&self) -> usize {
        self.mounted_rows_this_frame.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn cumulative_mounted_rows(&self) -> usize {
        self.cumulative_mounted_rows.load(Ordering::Acquire)
    }

    pub fn reset_frame_counter(&self) {
        self.mounted_rows_this_frame.store(0, Ordering::Release);
    }

    pub fn record_mount(&self) {
        self.mounted_rows_this_frame.fetch_add(1, Ordering::AcqRel);
        self.cumulative_mounted_rows.fetch_add(1, Ordering::AcqRel);
    }
}

/// WCAG AA compliant Light & Dark color palette encoded accurately via `Color::srgb` (linear sRGB).
#[derive(Debug, Clone, Copy)]
pub struct RuneThemePalette {
    pub dark: bool,
    pub canvas_bg: Color,
    pub surface_bg: Color,
    pub surface_alt: Color,
    pub border: Color,
    pub text_primary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_text: Color,
    pub secondary_bg: Color,
    pub secondary_hover: Color,
    pub destructive: Color,
    pub success: Color,
    pub warning: Color,
    pub sky: Color,
    pub input_bg: Color,
    pub scrim: Color,
}

impl RuneThemePalette {
    #[must_use]
    pub fn for_scheme(scheme: FyreColorScheme) -> Self {
        match scheme {
            FyreColorScheme::Dark => Self {
                dark: true,
                canvas_bg: Color::srgb(0x0b1020),
                surface_bg: Color::srgb(0x131b2e),
                surface_alt: Color::srgb(0x1e293b),
                border: Color::srgb(0x334155),
                text_primary: Color::srgb(0xf8fafc),
                text_muted: Color::srgb(0x94a3b8),
                accent: Color::srgb(0xff5a1f),
                accent_hover: Color::srgb(0xea580c),
                accent_text: Color::WHITE,
                secondary_bg: Color::srgb(0x1e293b),
                secondary_hover: Color::srgb(0x334155),
                destructive: Color::srgb(0xdc2626),
                success: Color::srgb(0x059669),
                warning: Color::srgb(0xd97706),
                sky: Color::srgb(0x38bdf8),
                input_bg: Color::srgb(0x0f172a),
                scrim: Color::srgba_u8(2, 6, 23, 184),
            },
            FyreColorScheme::Light => Self {
                dark: false,
                canvas_bg: Color::srgb(0xf8fafc),
                surface_bg: Color::WHITE,
                surface_alt: Color::srgb(0xf1f5f9),
                border: Color::srgb(0xcbd5e1),
                text_primary: Color::srgb(0x0f172a),
                text_muted: Color::srgb(0x475569),
                accent: Color::srgb(0xc2410c),
                accent_hover: Color::srgb(0x9a3412),
                accent_text: Color::WHITE,
                secondary_bg: Color::srgb(0xe2e8f0),
                secondary_hover: Color::srgb(0xcbd5e1),
                destructive: Color::srgb(0xb91c1c),
                success: Color::srgb(0x047857),
                warning: Color::srgb(0xb45309),
                sky: Color::srgb(0x0369a1),
                input_bg: Color::WHITE,
                scrim: Color::srgba_u8(15, 23, 42, 130),
            },
        }
    }
}

/// Strictly unidirectional UI action dispatched from a Rune `El` handler upward to [`FyreEngine`].
#[derive(Debug, Clone)]
pub enum FyreUiAction {
    Activate(FyreNodeId),
    Navigate(String),
    ToggleChecked { node_id: FyreNodeId, next_checked: bool },
    SelectValue { node_id: FyreNodeId, value: String },
    NumericValue { node_id: FyreNodeId, value: f64, min: Option<f64>, max: Option<f64>, step: Option<f64> },
    SelectColor { node_id: FyreNodeId, color: String },
    TextEdited { node_id: FyreNodeId },
    TextSubmitted { node_id: FyreNodeId },
    DismissModal(FyreNodeId),
    ResolveDialog(FyreDialogResponse),
    LifecycleAction(String),
    CustomEvent { node_id: FyreNodeId, name: String, detail_json: Option<String> },
}

/// Trait implemented by any Rune window state `S` hosting a Fyre tab tree.
pub trait FyreRuneState: 'static {
    fn handle_fyre_action(&mut self, action: FyreUiAction, tx: &mut Tx);
    fn text_edit_mut(&mut self, node_id: FyreNodeId, initial: &str, secure: bool) -> &mut TextEdit;
    fn text_edit_ref(&self, node_id: FyreNodeId) -> Option<&TextEdit>;
    fn prompt_edit_mut(&mut self) -> &mut TextEdit;
    fn virtual_row_key(&self, list_id: FyreNodeId, row_index: usize) -> String;
    fn build_virtual_row(&self, list_id: FyreNodeId, row_index: usize) -> El;
}

/// Ready-to-use concrete Rune window state embedding [`FyreEngine`], per-node [`TextEdit`]
/// drafts, virtualized row snapshots, and FIFO dialog prompt input.
pub struct FyreRuneAppState<H: FyreHost = LocalVmlMockHost> {
    pub engine: FyreEngine<H>,
    pub tab_id: FyreTabId,
    pub text_edits: HashMap<FyreNodeId, TextEdit>,
    pub prompt_edit: TextEdit,
    pub virtual_lists: Arc<Mutex<HashMap<FyreNodeId, VirtualListCache>>>,
    pub virtual_stats: Arc<Mutex<HashMap<FyreNodeId, Arc<VirtualListStats>>>>,
    pub last_rendered_node_keys: Vec<(FyreNodeId, String)>,
}

/// Snapshot of row child IDs backing a virtualized `<List>` / `<LazyVStack>` for `El::virtual_rows`.
#[derive(Clone)]
pub struct VirtualListCache {
    pub row_ids: Vec<FyreNodeId>,
    pub row_height: f32,
    pub palette: RuneThemePalette,
    pub reduced_motion: bool,
}

impl<H: FyreHost + 'static> FyreRuneAppState<H> {
    #[must_use]
    pub fn new(engine: FyreEngine<H>, tab_id: FyreTabId) -> Self {
        Self {
            engine,
            tab_id,
            text_edits: HashMap::new(),
            prompt_edit: TextEdit::default(),
            virtual_lists: Arc::new(Mutex::new(HashMap::new())),
            virtual_stats: Arc::new(Mutex::new(HashMap::new())),
            last_rendered_node_keys: Vec::new(),
        }
    }

    #[must_use]
    pub fn virtual_stats_for(&self, list_id: FyreNodeId) -> Option<Arc<VirtualListStats>> {
        self.virtual_stats
            .lock()
            .ok()
            .and_then(|m| m.get(&list_id).cloned())
    }

    /// Synchronizes local `TextEdit` instances with committed server/draft values before view build
    /// without clobbering unacknowledged in-flight keystrokes or caret offsets.
    pub fn sync_text_edits_from_store(&mut self) {
        let Some(session) = self.engine.session(self.tab_id) else {
            return;
        };
        let mut live_ids = HashSet::new();
        for (&nid, node) in session.store.nodes() {
            if matches!(
                node.tag.as_str(),
                "TextField" | "SecureField" | "TextEditor" | "SearchBar" | "DatePicker"
            ) {
                live_ids.insert(nid);
                let secure = node.tag == "SecureField";
                let target_text = node
                    .text_draft
                    .as_ref()
                    .map(|d| d.text.as_str())
                    .or(match node.control_state.as_ref() {
                        Some(FyreControlState::Text { value, .. }) => Some(value.as_str()),
                        Some(FyreControlState::Date(d)) => Some(d.as_str()),
                        _ => None,
                    })
                    .or_else(|| node.attr("value"))
                    .unwrap_or("");

                let in_flight = node.text_draft.as_ref().is_some_and(|d| {
                    d.local_edit_revision != 0
                        && d.local_edit_revision != d.acknowledged_edit_revision
                });

                let entry = self.text_edits.entry(nid).or_insert_with(|| {
                    let mut ed = TextEdit::new(target_text);
                    if secure {
                        ed = ed.secure();
                    }
                    ed
                });

                if !in_flight && entry.text != target_text {
                    let prev_u16_anchor = node
                        .text_draft
                        .as_ref()
                        .map(|d| d.selection_start_utf16);
                    let prev_u16_focus = node
                        .text_draft
                        .as_ref()
                        .map(|d| d.selection_end_utf16);
                    entry.text = target_text.to_owned();
                    let max_byte = entry.text.len();
                    entry.anchor = prev_u16_anchor
                        .map(|u| utf16_to_byte_offset(&entry.text, u))
                        .unwrap_or(max_byte)
                        .min(max_byte);
                    entry.focus = prev_u16_focus
                        .map(|u| utf16_to_byte_offset(&entry.text, u))
                        .unwrap_or(max_byte)
                        .min(max_byte);
                }
            }
        }
        self.text_edits.retain(|id, _| live_ids.contains(id));
    }

    /// Renders the active tab session (including modals, lifecycle overlays, and FIFO dialogs)
    /// into a concrete [`rune::El`] bound to `Self` as the Rune state type.
    #[must_use]
    pub fn render_active_tab(&self) -> El {
        self.render_active_tab_for::<Self>()
    }

    /// Renders the active tab session (including modals, lifecycle overlays, and FIFO dialogs)
    /// into a concrete [`rune::El`] bound to any outer Rune state `S: FyreRuneState`.
    #[must_use]
    pub fn render_active_tab_for<S: FyreRuneState>(&self) -> El {
        let scheme = self.engine.profile().color_scheme;
        let palette = RuneThemePalette::for_scheme(scheme);
        let Some(session) = self.engine.session(self.tab_id) else {
            return col()
                .w_full()
                .h_full()
                .fill(palette.canvas_bg)
                .items_center()
                .justify_center()
                .child(text("No active Fyre tab").color(palette.text_muted));
        };

        let reg_arc = self.engine.registry();
        let parser = self.engine.modifier_parser();
        let images = self.engine.image_loader();
        let reduced_motion = session.reduced_motion;

        let mut render_ctx = RenderCtx {
            registry: &reg_arc,
            parser: &parser,
            images: &images,
            palette,
            reduced_motion,
            diagnostics: Vec::new(),
            accessibility: FyreAccessibilityTree::default(),
            lifecycle_session: Some(session),
            virtual_lists: &self.virtual_lists,
            virtual_stats: &self.virtual_stats,
            text_edits: &self.text_edits,
        };

        // Check 4-tier lifecycle presentation (`Overlay` vs `Replace`).
        let lifecycle_mode = session.effective_lifecycle_presentation();
        let mut root_stack = col()
            .key("fyre-root-viewport")
            .w_full()
            .h_full()
            .min_h(0.0)
            .fill(palette.canvas_bg);

        if lifecycle_mode == Some(FyreLifecyclePresentation::Replace)
            && let Some(ref lc_store) = session.active_lifecycle_store
        {
            let lc_el = render_store_iterative::<S>(lc_store, &mut render_ctx);
            root_stack = root_stack.child(
                col()
                    .key("fyre-lifecycle-replace")
                    .transition(Transition::none())
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .padding(24.0)
                    .child(lc_el),
            );
        } else {
            let body_el = render_store_iterative::<S>(&session.store, &mut render_ctx);
            root_stack = root_stack.child(
                col()
                    .key("fyre-document-host")
                    .w_full()
                    .h_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(body_el),
            );

            // Overlay lifecycle banner/card if active in Overlay mode (preserving underlying DOM).
            if lifecycle_mode == Some(FyreLifecyclePresentation::Overlay)
                && let Some(ref lc_store) = session.active_lifecycle_store
            {
                let lc_el = render_store_iterative::<S>(lc_store, &mut render_ctx);
                root_stack = root_stack.child(
                    col()
                        .key("fyre-lifecycle-overlay")
                        .transition(Transition::none())
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .fill(palette.scrim)
                        .items_center()
                        .justify_center()
                        .padding(24.0)
                        .child(lc_el),
                );
            }
        }

        // Active modal presentation (`Sheet` vs `FullScreenCover`) preserving background DOM.
        if let Some(ref modal) = session.navigation.modal {
            let modal_body = render_store_iterative::<S>(&modal.store, &mut render_ctx);
            let dismiss_target = modal
                .store
                .root_id()
                .or_else(|| session.store.root_id())
                .unwrap_or(FyreNodeId(1));

            let is_cover = modal.kind == ModalPresentationKind::FullScreenCover;
            let header = row()
                .w_full()
                .items_center()
                .justify_between()
                .padding(14.0)
                .border(1.0, palette.border)
                .fill(palette.surface_alt)
                .child(
                    text(modal.title.clone())
                        .font(TextStyle::new(15.0, 600.0))
                        .color(palette.text_primary),
                )
                .child(
                    row()
                        .key("fyre-modal-dismiss")
                        .role("button")
                        .label("Dismiss modal")
                        .px(12.0)
                        .py(6.0)
                        .radius(6.0)
                        .fill(palette.secondary_bg)
                        .hover_fill(palette.secondary_hover)
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            s.handle_fyre_action(FyreUiAction::DismissModal(dismiss_target), tx);
                        })
                        .child(
                            text("Close")
                                .font(TextStyle::new(13.0, 500.0))
                                .color(palette.text_primary),
                        ),
                );

            let mut panel = col()
                .key(if is_cover { "fyre-modal-cover" } else { "fyre-modal-sheet" })
                .role("dialog")
                .label(modal.title.clone())
                .fill(palette.surface_bg)
                .border(1.0, palette.border)
                .shadow(10.0, 28.0, Color::srgba_u8(0, 0, 0, 128))
                .child(header)
                .child(
                    col()
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .padding(18.0)
                        .scroll(ScrollSpec::default())
                        .child(modal_body),
                );

            panel = if is_cover {
                panel.w_full().h_full()
            } else {
                panel.w(560.0).max_w_full().max_h(520.0).radius(14.0)
            };

            root_stack = root_stack.child(
                col()
                    .key("fyre-modal-backdrop")
                    .transition(Transition::none())
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(palette.scrim)
                    .items_center()
                    .justify_center()
                    .padding(if is_cover { 0.0 } else { 28.0 })
                    .child(panel),
            );
        }

        // Active FIFO native dialog (`Alert` / `Confirm` / `Prompt`).
        if let Some(dlg) = session.active_dialog() {
            let (title, message, is_prompt, has_cancel) = match &dlg.kind {
                FyreDialogKind::Alert(msg) => ("Alert", msg.as_str(), false, false),
                FyreDialogKind::Confirm(msg) => ("Confirm", msg.as_str(), false, true),
                FyreDialogKind::Prompt { message, .. } => ("Prompt", message.as_str(), true, true),
            };

            let mut card = col()
                .key("fyre-dialog-card")
                .role("alertdialog")
                .label(title)
                .w(420.0)
                .max_w_full()
                .padding(20.0)
                .gap(12.0)
                .radius(12.0)
                .fill(palette.surface_bg)
                .border(1.0, palette.border)
                .shadow(10.0, 28.0, Color::srgba_u8(0, 0, 0, 140))
                .child(
                    text(title)
                        .font(TextStyle::new(16.0, 700.0))
                        .color(palette.text_primary),
                )
                .child(
                    text(message.to_owned())
                        .font(TextStyle::new(13.0, 400.0))
                        .color(palette.text_muted)
                        .wrap(),
                );

            if is_prompt {
                card = card.child(
                    text_input(&self.prompt_edit, TextStyle::new(13.0, 400.0))
                    .key("fyre-dialog-prompt-input")
                    .single_line()
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .radius(6.0)
                    .fill(palette.input_bg)
                    .border(1.0, palette.border)
                    .color(palette.text_primary)
                    .on_edit(|s: &mut S| s.prompt_edit_mut()),
                );
            }

            let mut btns = row().w_full().justify_end().gap(8.0);
            if has_cancel {
                btns = btns.child(
                    row()
                        .key("fyre-dialog-cancel")
                        .role("button")
                        .label("Cancel")
                        .px(14.0)
                        .py(8.0)
                        .radius(6.0)
                        .fill(palette.secondary_bg)
                        .hover_fill(palette.secondary_hover)
                        .cursor(Cursor::Pointer)
                        .on_press(|s: &mut S, tx: &mut Tx| {
                            s.handle_fyre_action(
                                FyreUiAction::ResolveDialog(FyreDialogResponse::Dismissed),
                                tx,
                            );
                        })
                        .child(
                            text("Cancel")
                                .font(TextStyle::new(13.0, 500.0))
                                .color(palette.text_primary),
                        ),
                );
            }
            btns = btns.child(
                row()
                    .key("fyre-dialog-ok")
                    .role("button")
                    .label("OK")
                    .px(16.0)
                    .py(8.0)
                    .radius(6.0)
                    .fill(palette.accent)
                    .hover_fill(palette.accent_hover)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        let resp = if is_prompt {
                            FyreDialogResponse::Accepted(Some(s.prompt_edit_mut().text.clone()))
                        } else {
                            FyreDialogResponse::Accepted(None)
                        };
                        s.handle_fyre_action(FyreUiAction::ResolveDialog(resp), tx);
                    })
                    .child(
                        text("OK")
                            .font(TextStyle::new(13.0, 600.0))
                            .color(palette.accent_text),
                    ),
            );

            card = card.child(btns);
            root_stack = root_stack.child(
                col()
                    .key("fyre-dialog-backdrop")
                    .transition(Transition::none())
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(palette.scrim)
                    .items_center()
                    .justify_center()
                    .child(card),
            );
        }

        root_stack
    }
}

impl<H: FyreHost + 'static> FyreRuneState for FyreRuneAppState<H> {
    fn handle_fyre_action(&mut self, action: FyreUiAction, tx: &mut Tx) {
        let tab_id = self.tab_id;
        match action {
            FyreUiAction::Activate(node_id) => {
                self.engine
                    .dispatch_input(tab_id, FyreInputEvent::Activate { node_id });
            }
            FyreUiAction::Navigate(url) => {
                self.engine.navigate(tab_id, &url);
            }
            FyreUiAction::ToggleChecked { node_id, next_checked } => {
                let rev = self
                    .engine
                    .session_mut(tab_id)
                    .and_then(|s| s.store.get_mut(node_id))
                    .map(|n| {
                        let d = n.text_draft.get_or_insert_with(FyreTextDraftState::default);
                        let next = crate::store::next_edit_revision(d.local_edit_revision);
                        d.local_edit_revision = next;
                        next
                    })
                    .unwrap_or(1);
                self.engine.dispatch_input(
                    tab_id,
                    FyreInputEvent::EditControl {
                        node_id,
                        state: FyreControlState::Checked(next_checked),
                        edit_revision: rev,
                    },
                );
            }
            FyreUiAction::SelectValue { node_id, value } => {
                let rev = self
                    .engine
                    .session_mut(tab_id)
                    .and_then(|s| s.store.get_mut(node_id))
                    .map(|n| {
                        let d = n.text_draft.get_or_insert_with(FyreTextDraftState::default);
                        let next = crate::store::next_edit_revision(d.local_edit_revision);
                        d.local_edit_revision = next;
                        next
                    })
                    .unwrap_or(1);
                self.engine.dispatch_input(
                    tab_id,
                    FyreInputEvent::EditControl {
                        node_id,
                        state: FyreControlState::Selection(vec![value]),
                        edit_revision: rev,
                    },
                );
            }
            FyreUiAction::NumericValue { node_id, value, min, max, step } => {
                let rev = self
                    .engine
                    .session_mut(tab_id)
                    .and_then(|s| s.store.get_mut(node_id))
                    .map(|n| {
                        let d = n.text_draft.get_or_insert_with(FyreTextDraftState::default);
                        let next = crate::store::next_edit_revision(d.local_edit_revision);
                        d.local_edit_revision = next;
                        next
                    })
                    .unwrap_or(1);
                self.engine.dispatch_input(
                    tab_id,
                    FyreInputEvent::EditControl {
                        node_id,
                        state: FyreControlState::Numeric { value, min, max, step },
                        edit_revision: rev,
                    },
                );
            }
            FyreUiAction::SelectColor { node_id, color } => {
                let rev = self
                    .engine
                    .session_mut(tab_id)
                    .and_then(|s| s.store.get_mut(node_id))
                    .map(|n| {
                        let d = n.text_draft.get_or_insert_with(FyreTextDraftState::default);
                        let next = crate::store::next_edit_revision(d.local_edit_revision);
                        d.local_edit_revision = next;
                        next
                    })
                    .unwrap_or(1);
                self.engine.dispatch_input(
                    tab_id,
                    FyreInputEvent::EditControl {
                        node_id,
                        state: FyreControlState::Color(color),
                        edit_revision: rev,
                    },
                );
            }
            FyreUiAction::TextEdited { node_id } => {
                if let Some(ed) = self.text_edits.get(&node_id) {
                    let next_text = ed.text.clone();
                    let sel_start = byte_offset_to_utf16(&next_text, ed.anchor);
                    let sel_end = byte_offset_to_utf16(&next_text, ed.focus);
                    let rev = self
                        .engine
                        .session_mut(tab_id)
                        .and_then(|s| s.store.get_mut(node_id))
                        .map(|n| {
                            let draft = n
                                .text_draft
                                .get_or_insert_with(|| FyreTextDraftState::from_committed(""));
                            draft.record_local_edit(next_text.clone(), sel_start, sel_end)
                        })
                        .unwrap_or(1);
                    self.engine.dispatch_input(
                        tab_id,
                        FyreInputEvent::EditControl {
                            node_id,
                            state: FyreControlState::Text {
                                value: next_text,
                                selection_start: Some(sel_start as i32),
                                selection_end: Some(sel_end as i32),
                            },
                            edit_revision: rev,
                        },
                    );
                }
            }
            FyreUiAction::TextSubmitted { node_id } => {
                self.engine.dispatch_input(
                    tab_id,
                    FyreInputEvent::CustomEvent {
                        node_id,
                        name: "submit".to_owned(),
                        detail_json: None,
                    },
                );
            }
            FyreUiAction::DismissModal(target) => {
                self.engine.dismiss_modal(tab_id, target);
            }
            FyreUiAction::ResolveDialog(resp) => {
                let _ = self.engine.resolve_dialog(tab_id, resp);
                self.prompt_edit = TextEdit::default();
            }
            FyreUiAction::LifecycleAction(act) => {
                self.engine.handle_lifecycle_action(tab_id, &act);
            }
            FyreUiAction::CustomEvent { node_id, name, detail_json } => {
                self.engine.dispatch_input(
                    tab_id,
                    FyreInputEvent::CustomEvent { node_id, name, detail_json },
                );
            }
        }
        self.sync_text_edits_from_store();
        self.engine.flush_side_effects_to_tx::<Self>(tx);
    }

    fn text_edit_mut(&mut self, node_id: FyreNodeId, initial: &str, secure: bool) -> &mut TextEdit {
        self.text_edits.entry(node_id).or_insert_with(|| {
            let mut ed = TextEdit::new(initial);
            if secure {
                ed = ed.secure();
            }
            ed
        })
    }

    fn text_edit_ref(&self, node_id: FyreNodeId) -> Option<&TextEdit> {
        self.text_edits.get(&node_id)
    }

    fn prompt_edit_mut(&mut self) -> &mut TextEdit {
        &mut self.prompt_edit
    }

    fn virtual_row_key(&self, list_id: FyreNodeId, row_index: usize) -> String {
        if let Ok(map) = self.virtual_lists.lock()
            && let Some(cache) = map.get(&list_id)
            && let Some(row_id) = cache.row_ids.get(row_index)
        {
            return node_element_key(*row_id, None);
        }
        format!("fyre-vrow-{}-{}", list_id.0, row_index)
    }

    fn build_virtual_row(&self, list_id: FyreNodeId, row_index: usize) -> El {
        self.build_virtual_row_for::<Self>(list_id, row_index)
    }
}

impl<H: FyreHost + 'static> FyreRuneAppState<H> {
    /// Builds a virtualized `<List>` / `<LazyVStack>` row bound to any outer Rune state `S`.
    #[must_use]
    pub fn build_virtual_row_for<S: FyreRuneState>(&self, list_id: FyreNodeId, row_index: usize) -> El {
        if let Ok(stats_map) = self.virtual_stats.lock()
            && let Some(st) = stats_map.get(&list_id)
        {
            st.record_mount();
        }
        let cache = self
            .virtual_lists
            .lock()
            .ok()
            .and_then(|m| m.get(&list_id).cloned());
        let Some(cache) = cache else {
            return el().h(36.0);
        };
        let Some(&row_id) = cache.row_ids.get(row_index) else {
            return el().h(cache.row_height);
        };
        let Some(session) = self.engine.session(self.tab_id) else {
            return el().h(cache.row_height);
        };
        let reg_arc = self.engine.registry();
        let parser = self.engine.modifier_parser();
        let images = self.engine.image_loader();
        let mut ctx = RenderCtx {
            registry: &reg_arc,
            parser: &parser,
            images: &images,
            palette: cache.palette,
            reduced_motion: cache.reduced_motion,
            diagnostics: Vec::new(),
            accessibility: FyreAccessibilityTree::default(),
            lifecycle_session: Some(session),
            virtual_lists: &self.virtual_lists,
            virtual_stats: &self.virtual_stats,
            text_edits: &self.text_edits,
        };
        render_subtree_from_node::<S>(&session.store, row_id, &mut ctx)
    }
}

/// Canonical Rune element key for a Fyre VML node (`id="..."` if present, else `fyre-node-{id}`).
#[must_use]
pub fn node_element_key(node_id: FyreNodeId, dom_id: Option<&str>) -> String {
    match dom_id {
        Some(id) if !id.is_empty() => id.to_owned(),
        _ => format!("fyre-node-{}", node_id.0),
    }
}

/// Synchronizes live [`GeometrySnapshot`] bounds and viewport metrics from a laid-out
/// [`rune::Runtime`] into [`FyreEngine`]'s active tab session (`SPEC.md` §11.2).
pub fn sync_geometry_from_runtime<H: FyreHost + 'static>(
    rt: &Runtime<FyreRuneAppState<H>>,
) -> usize {
    let (vw, vh) = rt.viewport();
    let scale = rt.env().scale;
    let tab_id = rt.state.tab_id;
    let Some(session) = rt.state.engine.session(tab_id) else {
        return 0;
    };
    session.geometry.update_viewport(FyreViewportMetrics {
        width: f64::from(vw),
        height: f64::from(vh),
        scale_factor: f64::from(scale),
        refresh_rate_hz: 60.0,
    });

    // Map Rune element keys back to FyreNodeIds.
    let mut key_to_node: HashMap<String, FyreNodeId> =
        HashMap::with_capacity(session.store.len());
    for (&nid, node) in session.store.nodes() {
        key_to_node.insert(node_element_key(nid, node.dom_id()), nid);
    }

    let mut updated = 0usize;
    for info in rt.elements() {
        let key_tail = info.path.rsplit('/').next().unwrap_or(&info.path);
        if let Some(&nid) = key_to_node.get(key_tail) {
            let [x, y, w, h] = info.rect;
            let scroll = rt.scroll_offset_f64(key_tail).map(|(sx, sy)| {
                let (mx, my) = rt.scroll_max_f64(key_tail).unwrap_or((0.0, 0.0));
                FyreScrollMetrics {
                    offset_x: sx,
                    offset_y: sy,
                    content_width: f64::from(w) + mx,
                    content_height: f64::from(h) + my,
                    viewport_width: f64::from(w),
                    viewport_height: f64::from(h),
                }
            });
            if w > 0.0 || h > 0.0 {
                session.geometry.update_node(
                    nid,
                    FyreRect {
                        x: f64::from(x),
                        y: f64::from(y),
                        width: f64::from(w),
                        height: f64::from(h),
                    },
                    true,
                    0,
                    scroll,
                    None,
                );
                updated += 1;
            } else if let Some(metrics) = scroll {
                session.geometry.update_scroll(nid, metrics);
            }
        }
    }
    updated
}

/// Internal per-frame rendering context shared during iterative traversal.
pub struct RenderCtx<'a> {
    pub registry: &'a Arc<std::sync::RwLock<FyreElementRegistry>>,
    pub parser: &'a Arc<RuneModifierParser>,
    pub images: &'a Arc<FyreImageLoader>,
    pub palette: RuneThemePalette,
    pub reduced_motion: bool,
    pub diagnostics: Vec<FyreDiagnostic>,
    pub accessibility: FyreAccessibilityTree,
    pub lifecycle_session: Option<&'a crate::engine::FyreTabSession>,
    pub virtual_lists: &'a Arc<Mutex<HashMap<FyreNodeId, VirtualListCache>>>,
    pub virtual_stats: &'a Arc<Mutex<HashMap<FyreNodeId, Arc<VirtualListStats>>>>,
    pub text_edits: &'a HashMap<FyreNodeId, TextEdit>,
}

/// Public entry point rendering a [`FyreNodeStore`] strictly iteratively (zero recursion)
/// and returning the root [`rune::El`], collected render diagnostics, and 14-attr WAI-ARIA tree.
#[allow(clippy::too_many_arguments)]
pub fn render_tab_tree<S: FyreRuneState>(
    store: &FyreNodeStore,
    registry: &Arc<std::sync::RwLock<FyreElementRegistry>>,
    parser: &Arc<RuneModifierParser>,
    images: &Arc<FyreImageLoader>,
    color_scheme: FyreColorScheme,
    reduced_motion: bool,
    text_edits: &HashMap<FyreNodeId, TextEdit>,
    virtual_lists: &Arc<Mutex<HashMap<FyreNodeId, VirtualListCache>>>,
    virtual_stats: &Arc<Mutex<HashMap<FyreNodeId, Arc<VirtualListStats>>>>,
) -> (El, Vec<FyreDiagnostic>, FyreAccessibilityTree) {
    let mut ctx = RenderCtx {
        registry,
        parser,
        images,
        palette: RuneThemePalette::for_scheme(color_scheme),
        reduced_motion,
        diagnostics: Vec::new(),
        accessibility: FyreAccessibilityTree::default(),
        lifecycle_session: None,
        virtual_lists,
        virtual_stats,
        text_edits,
    };
    let root = render_store_iterative::<S>(store, &mut ctx);
    (root, ctx.diagnostics, ctx.accessibility)
}

/// Renders an entire [`FyreNodeStore`] starting at `store.root_id()` iteratively.
pub fn render_store_iterative<S: FyreRuneState>(store: &FyreNodeStore, ctx: &mut RenderCtx<'_>) -> El {
    let Some(root_id) = store.root_id() else {
        return el().w(0.0).h(0.0);
    };
    render_subtree_from_node::<S>(store, root_id, ctx)
}

enum IterFrame {
    Enter { node_id: FyreNodeId, depth: usize },
    Leave { node_id: FyreNodeId, child_start: usize },
}

/// Iterative post-order tree builder over `&FyreNodeStore` (`O(1)` Rust call-stack depth!).
/// Flattens descendants beyond [`MAX_RUNE_RENDER_DEPTH`] into siblings so Rune's own layout
/// and Drop passes remain stack-safe even on 2,000+ deep VML trees (`deep_tree_2000.bin`).
fn render_subtree_from_node<S: FyreRuneState>(
    store: &FyreNodeStore,
    start_id: FyreNodeId,
    ctx: &mut RenderCtx<'_>,
) -> El {
    let mut stack = vec![IterFrame::Enter { node_id: start_id, depth: 0 }];
    let mut results: Vec<El> = Vec::new();
    let mut visited = HashSet::new();
    let mut depth_warned = false;

    while let Some(frame) = stack.pop() {
        match frame {
            IterFrame::Enter { node_id, depth } => {
                if !visited.insert(node_id) {
                    continue;
                }
                let Some(node) = store.get(node_id) else {
                    continue;
                };

                // Virtualized `<List>` / `<LazyVStack>`: do NOT eagerly enter row children!
                // Rune's `El::virtual_rows` will lazily build ONLY visible viewport rows!
                let is_virtual_list = node.kind == FyreNodeKind::Element
                    && matches!(node.tag.as_str(), "List" | "LazyVStack")
                    && !node.children.is_empty();

                // `<Table>` and `<TabView>` and `<AsyncImage>` inspect their direct child metadata.
                let is_leaf_or_special = node.kind == FyreNodeKind::Text
                    || is_virtual_list
                    || matches!(
                        node.tag.as_str(),
                        "Table"
                            | "TabView"
                            | "AsyncImage"
                            | "Markdown"
                            | "Code"
                            | "TextField"
                            | "SecureField"
                            | "TextEditor"
                            | "SearchBar"
                            | "DatePicker"
                            | "Picker"
                            | "SegmentedControl"
                            | "ColorPicker"
                            | "Slider"
                            | "Stepper"
                            | "ProgressView"
                            | "Gauge"
                            | "Spinner"
                            | "Chart"
                            | "Canvas"
                            | "Rectangle"
                            | "RoundedRectangle"
                            | "Circle"
                            | "Capsule"
                            | "Ellipse"
                            | "Path"
                            | "Image"
                            | "Svg"
                            | "Symbol"
                            | "Icon"
                            | "Spacer"
                            | "Divider"
                            | "ContentUnavailableView"
                    );

                if is_leaf_or_special || node.children.is_empty() {
                    let built = build_single_node::<S>(store, node, Vec::new(), ctx);
                    results.push(built);
                    continue;
                }

                // Beyond MAX_RUNE_RENDER_DEPTH, flatten deeper descendants iteratively so we
                // preserve all text/content while bounding Rune's recursive layout/Drop depth.
                if depth >= MAX_RUNE_RENDER_DEPTH {
                    if !depth_warned {
                        depth_warned = true;
                        ctx.diagnostics.push(
                            FyreDiagnostic::warning(
                                diag_codes::VIEW_CONSTRAINT,
                                format!(
                                    "Tree exceeded {MAX_RUNE_RENDER_DEPTH} visual nesting levels; flattening deeper descendants iteratively"
                                ),
                            )
                            .with_node(node_id),
                        );
                    }
                    let flat_text = store.collect_text_iterative(node_id);
                    if !flat_text.is_empty() {
                        results.push(
                            text(flat_text)
                                .key(node_element_key(node.id, node.dom_id()))
                                .font(TextStyle::new(13.0, 400.0))
                                .color(ctx.palette.text_primary)
                                .wrap(),
                        );
                    } else {
                        results.push(el().key(node_element_key(node.id, node.dom_id())));
                    }
                    continue;
                }

                let child_start = results.len();
                stack.push(IterFrame::Leave { node_id, child_start });
                for &child_id in node.children.iter().rev() {
                    stack.push(IterFrame::Enter { node_id: child_id, depth: depth + 1 });
                }
            }
            IterFrame::Leave { node_id, child_start } => {
                let children: Vec<El> = results.drain(child_start..).collect();
                if let Some(node) = store.get(node_id) {
                    let built = build_single_node::<S>(store, node, children, ctx);
                    results.push(built);
                }
            }
        }
    }

    results.pop().unwrap_or_else(|| el().w(0.0).h(0.0))
}

fn build_single_node<S: FyreRuneState>(
    store: &FyreNodeStore,
    node: &FyreNode,
    children: Vec<El>,
    ctx: &mut RenderCtx<'_>,
) -> El {
    let key = node_element_key(node.id, node.dom_id());

    if node.kind == FyreNodeKind::Text {
        let content = node.text.trim();
        if content.is_empty() {
            return el().w(0.0).h(0.0);
        }
        return text(node.text.clone())
            .key(key)
            .font(TextStyle::new(14.0, 400.0))
            .color(ctx.palette.text_primary)
            .wrap();
    }

    // Resolve VSS 1.1.0 cascade + inline `style="..."`.
    let empty_vars = BTreeMap::new();
    let (style, style_diags) = ctx.parser.resolve_styles(
        node.id,
        &node.tag,
        &node.resolved_styles,
        node.effective_inline_style(),
        &node.attributes,
        &empty_vars,
    );
    ctx.diagnostics.extend(style_diags);

    // Extract sanitized attributes & ALL 14 WAI-ARIA attributes.
    let (attr_w, attr_h, attr_opacity, attr_spacing, is_disabled, a11y_node) = {
        let mut safe = SafeAttributes::new(node.id, &node.attributes, &mut ctx.diagnostics);
        // Validate common numeric attributes so malformed NaN/out-of-range triggers FYRE-ATTR-001.
        let attr_w = safe.f32_opt("width", 0.0, 16_384.0);
        let attr_h = safe.f32_opt("height", 0.0, 16_384.0);
        let attr_opacity = safe.f32_opt("opacity", 0.0, 1.0);
        let attr_spacing = safe.f32_opt("spacing", 0.0, 512.0);
        let is_disabled = style.disabled || safe.bool_or("disabled", false);

        let a11y_node = safe.extract_aria(
            &node.tag,
            style.accessibility_label.as_deref(),
            style.accessibility_hint.as_deref(),
            style.accessibility_role.as_deref(),
        );
        (attr_w, attr_h, attr_opacity, attr_spacing, is_disabled, a11y_node)
    };

    if let Some(live) = a11y_node.live {
        let msg = store.collect_text_iterative(node.id);
        if !msg.trim().is_empty() {
            ctx.accessibility.live_announcements.push((msg, live));
        }
    }
    ctx.accessibility.record(a11y_node.clone());

    // VML envelope root containers (`<body>`, `<vml>`, `<html>`) fill the viewport cleanly
    // without emitting unknown-tag diagnostics so child `<ScrollView>`s inherit bounded height.
    if matches!(node.tag.as_str(), "body" | "vml" | "html") {
        let mut root_box = col()
            .key(key)
            .w_full()
            .h_full()
            .grow(1.0)
            .min_h(0.0)
            .children(children);
        root_box = style.apply_to_el(root_box, ctx.reduced_motion);
        return apply_aria_to_el(root_box, &a11y_node);
    }

    // Look up tag in boot-frozen registry (BuiltIn / Custom / Unknown + typo hint).
    enum Dispatch {
        BuiltIn(&'static str),
        Custom(crate::registry::CustomViewRenderer),
        Unknown(Option<String>),
    }
    let dispatch = {
        let guard = ctx.registry.read().ok();
        match guard.as_ref().map(|r| r.lookup(&node.tag)) {
            Some(TagLookupResult::BuiltIn(tag)) => Dispatch::BuiltIn(tag),
            Some(TagLookupResult::Custom(renderer)) => Dispatch::Custom(Arc::clone(renderer)),
            Some(TagLookupResult::Unknown { typo_suggestion }) => Dispatch::Unknown(typo_suggestion),
            None => Dispatch::Unknown(None),
        }
    };

    let mut built = match dispatch {
        Dispatch::Custom(renderer) => {
            let text_content = store.collect_text_iterative(node.id);
            let cv_ctx = CustomViewContext {
                node_id: node.id,
                tag: &node.tag,
                attributes: &node.attributes,
                text: &text_content,
                style: &style,
                children,
            };
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| renderer(cv_ctx))) {
                Ok(Ok(custom_el)) => custom_el.key(key),
                Ok(Err(err_msg)) => {
                    ctx.diagnostics.push(
                        FyreDiagnostic::error(
                            diag_codes::VIEW_FAULT,
                            format!("Custom view <{}> failed: {err_msg}", node.tag),
                        )
                        .with_node(node.id),
                    );
                    render_fault_isolated_placeholder(&key, &node.tag, &err_msg, ctx.palette)
                }
                Err(_) => {
                    ctx.diagnostics.push(
                        FyreDiagnostic::error(
                            diag_codes::VIEW_FAULT,
                            format!("Custom view <{}> panicked (isolated via FYRE-VIEW-001)", node.tag),
                        )
                        .with_node(node.id),
                    );
                    render_fault_isolated_placeholder(
                        &key,
                        &node.tag,
                        "panicked during render (isolated)",
                        ctx.palette,
                    )
                }
            }
        }
        Dispatch::Unknown(typo) => {
            if let Some(suggestion) = typo {
                ctx.diagnostics.push(
                    FyreDiagnostic::warning(
                        diag_codes::TAG_CASING,
                        format!("Unknown tag <{}> — did you mean <{suggestion}>?", node.tag),
                    )
                    .with_node(node.id),
                );
            } else {
                ctx.diagnostics.push(
                    FyreDiagnostic::warning(
                        diag_codes::TAG_UNKNOWN,
                        format!("Unknown VML tag <{}>; rendering children transparently", node.tag),
                    )
                    .with_node(node.id),
                );
            }
            col().key(key).children(children)
        }
        Dispatch::BuiltIn(tag) => render_builtin_element::<S>(
            store,
            node,
            tag,
            &key,
            children,
            &style,
            attr_w,
            attr_h,
            attr_spacing,
            is_disabled,
            &a11y_node,
            ctx,
        ),
    };

    // Apply numeric attribute width/height/opacity when not overridden by style.
    if style.width.is_none()
        && let Some(w) = attr_w
    {
        built = built.w(w);
    }
    if style.height.is_none()
        && let Some(h) = attr_h
    {
        built = built.h(h);
    }
    if style.opacity.is_none()
        && let Some(op) = attr_opacity
    {
        built = built.opacity(op);
    }

    // Apply all resolved VSS / inline Rune modifiers directly onto `rune::El`.
    built = style.apply_to_el(built, ctx.reduced_motion);

    // Apply all 14 standard WAI-ARIA attributes directly onto `rune::El`.
    apply_aria_to_el(built, &a11y_node)
}

#[allow(clippy::too_many_arguments)]
fn render_builtin_element<S: FyreRuneState>(
    store: &FyreNodeStore,
    node: &FyreNode,
    tag: &'static str,
    key: &str,
    children: Vec<El>,
    style: &RuneResolvedStyle,
    attr_w: Option<f32>,
    attr_h: Option<f32>,
    attr_spacing: Option<f32>,
    is_disabled: bool,
    a11y: &FyreAccessibilityNode,
    ctx: &mut RenderCtx<'_>,
) -> El {
    let p = ctx.palette;
    let nid = node.id;

    match tag {
        // =====================================================================
        // 1. LAYOUT PRIMITIVES (15)
        // =====================================================================
        "VStack" | "Group" | "Box" | "SafeArea" | "Overlay" | "NavigationStack" | "Form"
        | "ForEach" | "Template" => {
            let mut c = col().key(key).min_w(0.0);
            if let Some(sp) = attr_spacing {
                c = c.gap(sp);
            }
            if tag == "Form" && style.gap.is_none() && attr_spacing.is_none() {
                c = c.gap(12.0);
            }
            if tag == "SafeArea" && style.p.is_none() {
                c = c.padding(12.0);
            }
            c.children(children)
        }
        "HStack" | "Toolbar" => {
            let mut r = row().key(key).min_w(0.0).items_center();
            if let Some(sp) = attr_spacing {
                r = r.gap(sp);
            } else if tag == "Toolbar" && style.gap.is_none() {
                r = r.gap(8.0);
            }
            r.children(children)
        }
        "ZStack" => {
            // Layered overlay stack where each child overlays cleanly inside the container.
            let mut container = col().key(key);
            if children.len() <= 1 {
                container = container.children(children);
            } else {
                let mut iter = children.into_iter();
                if let Some(base) = iter.next() {
                    container = container.child(base);
                }
                let overlays: Vec<El> = iter.collect();
                container = container.child(
                    row()
                        .w_full()
                        .justify_end()
                        .padding(10.0)
                        .gap(8.0)
                        .children(overlays),
                );
            }
            container
        }
        "ScrollView" => {
            let axes = node.attr("axes").unwrap_or("vertical");
            let has_explicit_h = style.height.is_some() || attr_h.is_some();
            let mut sc = col().key(key).w_full().min_h(0.0);
            if !has_explicit_h {
                sc = sc.grow(1.0);
            }
            sc = match axes {
                "horizontal" | "x" => sc.scroll_x(),
                "both" | "xy" => sc.scroll_xy(),
                _ => sc.scroll(ScrollSpec::default()),
            };
            sc.children(children)
        }
        "Grid" => {
            let cols = style.grid_columns.unwrap_or_else(|| {
                node.attr("columns")
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(2)
                    .clamp(1, 12)
            });
            // Use `minmax(0, 1fr)` so grid columns shrink cleanly below min-content on narrow viewports.
            let tracks: Vec<GridTrack> = (0..cols).map(|_| GridTrack::new(0.0, 1.0)).collect();
            let gap = style
                .gap
                .map(|g| g.to_px())
                .or(attr_spacing)
                .unwrap_or(12.0);
            el().key(key)
                .w_full()
                .min_w(0.0)
                .grid_columns(&tracks)
                .gaps(gap, gap)
                .children(children)
        }
        "SplitView" => {
            let is_vertical = node.attr("axis").is_some_and(|a| a.eq_ignore_ascii_case("vertical"));
            if is_vertical {
                col().key(key).w_full().gap(12.0).children(children)
            } else {
                row().key(key).w_full().gap(12.0).children(children)
            }
        }
        "Spacer" => {
            let mut sp = spacer().key(key);
            if let Some(min) = node.attr("minLength").and_then(|s| s.parse::<f32>().ok()) {
                sp = sp.min_w(min).min_h(min);
            }
            sp
        }
        "Divider" => rule(1.0, p.border).key(key).w_full(),
        "Section" | "GroupBox" => {
            let mut box_el = col()
                .key(key)
                .w_full()
                .min_w(0.0)
                .gap(10.0)
                .padding(14.0)
                .radius(10.0)
                .fill(p.surface_bg)
                .border(1.0, p.border);
            if let Some(title) = node.attr("title") {
                box_el = box_el.child(
                    text(title.to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(p.text_muted)
                        .wrap(),
                );
            }
            box_el.children(children)
        }
        "Card" => {
            let mut card = col()
                .key(key)
                .w_full()
                .min_w(0.0)
                .gap(10.0)
                .padding(16.0)
                .radius(12.0)
                .fill(p.surface_bg)
                .border(1.0, p.border);
            if let Some(title) = node.attr("title") {
                card = card.child(
                    text(title.to_owned())
                        .font(TextStyle::new(15.0, 600.0))
                        .color(p.text_primary)
                        .wrap(),
                );
            }
            card.children(children)
        }

        // =====================================================================
        // 2. COLLECTIONS & VIRTUALIZED LISTS (6)
        // =====================================================================
        "List" | "LazyVStack" => {
            let est_h = node
                .attr("rowHeight")
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v >= 12.0)
                .unwrap_or(40.0);
            let row_ids = node.children.clone();
            let count = row_ids.len();

            if let Ok(mut map) = ctx.virtual_lists.lock() {
                map.insert(
                    nid,
                    VirtualListCache {
                        row_ids,
                        row_height: est_h,
                        palette: p,
                        reduced_motion: ctx.reduced_motion,
                    },
                );
            }
            if let Ok(mut smap) = ctx.virtual_stats.lock() {
                let st = smap
                    .entry(nid)
                    .or_insert_with(|| Arc::new(VirtualListStats::default()));
                st.total_rows.store(count, Ordering::Release);
                st.reset_frame_counter();
            }

            let viewport_h = attr_h
                .or_else(|| style.height.map(|h| h.to_px()))
                .unwrap_or(260.0)
                .max(80.0);

            let vlist_inner = col()
                .key(format!("{key}-vrows"))
                .w_full()
                .gap(4.0)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count,
                    est_h,
                    move |s: &S, idx: usize| Cow::Owned(s.virtual_row_key(nid, idx)),
                    move |s: &S, idx: usize| s.build_virtual_row(nid, idx),
                );

            col()
                .key(key)
                .w_full()
                .h(viewport_h)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(vlist_inner)
        }
        "Table" => render_table::<S>(store, node, key, ctx),
        "TableColumn" | "TableRow" => row().key(key).w_full().gap(8.0).children(children),

        // =====================================================================
        // 3. TEXT & MARKDOWN (8)
        // =====================================================================
        "Text" => {
            let raw = store.collect_text_iterative(nid);
            let resolved = if let Some(context_key) = node.attr("context")
                && let Some(sess) = ctx.lifecycle_session
            {
                sess.resolve_lifecycle_context(context_key, &raw)
            } else {
                raw
            };
            let ts = style.to_text_style(14.0, 400.0);
            let col_c = style.foreground.unwrap_or(p.text_primary);
            let mut t = text(resolved)
                .key(key)
                .min_w(0.0)
                .shrink()
                .font(ts)
                .color(col_c);
            if let Some(al) = style.text_align {
                t = t.align(al.to_rune());
            }
            if style.truncate {
                t = t.truncate();
            } else {
                t = t.wrap();
            }
            t
        }
        "Heading" | "Title" => {
            let level = node
                .attr("level")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(if tag == "Title" { 1 } else { 2 })
                .clamp(1, 6);
            let (def_sz, def_w) = match level {
                1 => (24.0, 700.0),
                2 => (18.0, 600.0),
                3 => (15.0, 600.0),
                _ => (14.0, 500.0),
            };
            let ts = style.to_text_style(def_sz, def_w);
            let content = store.collect_text_iterative(nid);
            text(content)
                .key(key)
                .role("heading")
                .level(level)
                .min_w(0.0)
                .shrink()
                .font(ts)
                .color(style.foreground.unwrap_or(p.text_primary))
                .wrap()
        }
        "Label" => {
            let content = store.collect_text_iterative(nid);
            let icon_txt = node.attr("icon").or_else(|| node.attr("systemImage"));
            let ts = style.to_text_style(13.0, 500.0);
            let mut r = row().key(key).min_w(0.0).items_center().gap(6.0);
            if let Some(ic) = icon_txt {
                r = r.child(
                    text(ic.to_owned())
                        .font(ts)
                        .color(style.foreground.unwrap_or(p.accent)),
                );
            }
            r.child(
                text(content)
                    .min_w(0.0)
                    .shrink()
                    .font(ts)
                    .color(style.foreground.unwrap_or(p.text_primary))
                    .wrap(),
            )
        }
        "Badge" => {
            let content = store.collect_text_iterative(nid);
            let (bg, fg) = match node.attr("variant") {
                Some("success") => (p.success, Color::WHITE),
                Some("destructive") | Some("error") => (p.destructive, Color::WHITE),
                Some("warning") => (p.warning, Color::WHITE),
                Some("accent") => (p.accent, p.accent_text),
                _ => (p.surface_alt, p.text_primary),
            };
            row()
                .key(key)
                .w_fit()
                .max_w_full()
                .px(10.0)
                .py(3.0)
                .radius(999.0)
                .fill(style.background.unwrap_or(bg))
                .border(1.0, style.border_color.unwrap_or(p.border))
                .items_center()
                .child(
                    text(content)
                        .font(style.to_text_style(11.5, 600.0))
                        .color(style.foreground.unwrap_or(fg)),
                )
        }
        "Code" => {
            let content = store.collect_text_iterative(nid);
            let mut ts = TextStyle::new(style.font_size.unwrap_or(12.5), 400.0);
            ts.family = Family::SystemMono;
            ts.line_height = 18.0;
            col()
                .key(key)
                .w_full()
                .padding(12.0)
                .radius(8.0)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .child(text(content).font(ts).color(p.sky).wrap())
        }
        "Markdown" => {
            let src = node
                .attr("source")
                .map(str::to_owned)
                .unwrap_or_else(|| store.collect_text_iterative(nid));
            let kit = Kit::neutral(p.dark);
            col()
                .key(key)
                .w_full()
                .child(Markdown::new(&src).build(&kit))
        }
        "Link" | "NavigationLink" => {
            let label = store.collect_text_iterative(nid);
            let href = node
                .attr("href")
                .or_else(|| node.attr("destination"))
                .unwrap_or("")
                .to_owned();
            let mut r = row()
                .key(key)
                .role("link")
                .label(label.clone())
                .w_fit()
                .max_w_full()
                .focusable(!is_disabled)
                .cursor(if is_disabled { Cursor::NotAllowed } else { Cursor::Pointer })
                .px(6.0)
                .py(4.0)
                .radius(6.0)
                .child(
                    text(label)
                        .font(style.to_text_style(13.5, 500.0))
                        .color(style.foreground.unwrap_or(p.sky)),
                );
            if !is_disabled {
                r = r
                    .hover_fill(p.secondary_bg)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        if !href.is_empty() {
                            s.handle_fyre_action(FyreUiAction::Navigate(href.clone()), tx);
                        } else {
                            s.handle_fyre_action(FyreUiAction::Activate(nid), tx);
                        }
                    });
            }
            r
        }

        // =====================================================================
        // 4. INTERACTIVE FORM CONTROLS (17) — STRICTLY UNIDIRECTIONAL
        // =====================================================================
        "Button" => {
            let label = store.collect_text_iterative(nid);
            let variant = node.attr("variant").unwrap_or("secondary");
            let (bg, hover_bg, fg, border_c) = match variant {
                "primary" => (p.accent, p.accent_hover, p.accent_text, p.accent),
                "destructive" => (p.destructive, p.destructive, Color::WHITE, p.destructive),
                "ghost" => (Color::TRANSPARENT, p.secondary_bg, p.text_primary, p.border),
                _ => (p.secondary_bg, p.secondary_hover, p.text_primary, p.border),
            };
            let lifecycle_action = node.attr("action").map(str::to_owned);
            let mut btn = row()
                .key(key)
                .role("button")
                .label(if let Some(ref l) = a11y.label { l.clone() } else { label.clone() })
                .w_fit()
                .max_w_full()
                .min_w(0.0)
                .px(14.0)
                .py(8.0)
                .radius(8.0)
                .items_center()
                .justify_center()
                .fill(style.background.unwrap_or(bg))
                .border(1.0, style.border_color.unwrap_or(border_c));

            if is_disabled {
                btn = btn.disabled(true).opacity(0.45).cursor(Cursor::NotAllowed);
            } else {
                btn = btn
                    .focusable(true)
                    .hover_fill(style.hover_bg.unwrap_or(hover_bg))
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        if let Some(ref act) = lifecycle_action {
                            s.handle_fyre_action(FyreUiAction::LifecycleAction(act.clone()), tx);
                        } else {
                            s.handle_fyre_action(FyreUiAction::Activate(nid), tx);
                        }
                    });
            }
            btn.child(
                text(label)
                    .font(style.to_text_style(13.0, 600.0))
                    .color(style.foreground.unwrap_or(fg)),
            )
        }
        "TextField" | "SecureField" | "TextEditor" | "SearchBar" | "DatePicker" => {
            let secure = tag == "SecureField";
            let multiline = tag == "TextEditor";
            let placeholder = node.attr("placeholder").unwrap_or(if tag == "DatePicker" {
                "YYYY-MM-DD"
            } else if tag == "SearchBar" {
                "Search…"
            } else {
                ""
            });
            let initial_val = node
                .text_draft
                .as_ref()
                .map(|d| d.text.as_str())
                .or(match node.control_state.as_ref() {
                    Some(FyreControlState::Text { value, .. }) => Some(value.as_str()),
                    Some(FyreControlState::Date(d)) => Some(d.as_str()),
                    _ => None,
                })
                .or_else(|| node.attr("value"))
                .unwrap_or("")
                .to_owned();

            let fallback_edit = {
                let mut e = TextEdit::new(&initial_val);
                if secure {
                    e = e.secure();
                }
                e
            };
            let edit_ref = ctx.text_edits.get(&nid).unwrap_or(&fallback_edit);
            let ts = style.to_text_style(13.5, 400.0);

            let mut inp = text_input(edit_ref, ts)
                .key(key)
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(8.0)
                .radius(8.0)
                .fill(p.input_bg)
                .border(1.0, p.border)
                .color(p.text_primary)
                .placeholder(placeholder.to_owned(), p.text_muted);
            if a11y.label.is_none() && a11y.labelled_by.is_none() && !placeholder.is_empty() {
                inp = inp.label(placeholder.to_owned());
            }

            if multiline {
                inp = inp.min_h(76.0).return_inserts_newline(true);
            } else {
                inp = inp.single_line().min_h(36.0);
            }
            if secure {
                inp = inp.secure();
            }
            if tag == "SearchBar" {
                inp = inp.role("searchbox");
            }
            if !is_disabled {
                let init_clone = initial_val.clone();
                inp = inp
                    .on_edit(move |s: &mut S| s.text_edit_mut(nid, &init_clone, secure))
                    .on_input_change(move |s: &mut S, tx: &mut Tx| {
                        s.handle_fyre_action(FyreUiAction::TextEdited { node_id: nid }, tx);
                    })
                    .on_submit(move |s: &mut S, tx: &mut Tx| {
                        s.handle_fyre_action(FyreUiAction::TextSubmitted { node_id: nid }, tx);
                    });
            } else {
                inp = inp.disabled(true).opacity(0.5);
            }
            inp
        }
        "Checkbox" | "Toggle" | "Switch" | "Radio" => {
            let label = store.collect_text_iterative(nid);
            let checked = match node.control_state.as_ref() {
                Some(FyreControlState::Checked(b)) => *b,
                _ => node
                    .attr("checked")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1"),
            };
            let role = match tag {
                "Checkbox" => "checkbox",
                "Radio" => "radio",
                _ => "switch",
            };
            let radio_val = node.attr("value").map(str::to_owned);

            let indicator = match tag {
                "Toggle" | "Switch" => {
                    let track_bg = if checked { p.accent } else { p.secondary_bg };
                    let knob = el()
                        .key(format!("{key}-knob"))
                        .size(16.0, 16.0)
                        .absolute(if checked { 19.0 } else { 3.0 }, 3.0)
                        .radius(999.0)
                        .fill(Color::WHITE);
                    let mut track = el()
                        .key(format!("{key}-track"))
                        .size(38.0, 22.0)
                        .radius(999.0)
                        .fill(track_bg)
                        .border(1.0, if checked { p.accent } else { p.border })
                        .child(knob);
                    if !ctx.reduced_motion {
                        track = track.motion(Spring::new(0.20, 0.0)).animate_layout();
                    }
                    track
                }
                "Radio" => {
                    let mut outer = row()
                        .size(18.0, 18.0)
                        .radius(999.0)
                        .items_center()
                        .justify_center()
                        .fill(p.input_bg)
                        .border(2.0, if checked { p.accent } else { p.border });
                    if checked {
                        outer = outer.child(el().size(8.0, 8.0).radius(999.0).fill(p.accent));
                    }
                    outer
                }
                _ => {
                    let mut box_el = row()
                        .size(18.0, 18.0)
                        .radius(4.0)
                        .items_center()
                        .justify_center()
                        .fill(if checked { p.accent } else { p.input_bg })
                        .border(1.5, if checked { p.accent } else { p.border });
                    if checked {
                        box_el = box_el.child(
                            text("✓")
                                .font(TextStyle::new(12.0, 700.0))
                                .color(Color::WHITE),
                        );
                    }
                    box_el
                }
            };

            let mut ctrl = row()
                .key(key)
                .role(role)
                .label(label.clone())
                .checked(checked)
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .py(4.0)
                .child(indicator)
                .child(
                    text(label)
                        .font(style.to_text_style(13.5, 400.0))
                        .color(p.text_primary),
                );
            if !is_disabled {
                ctrl = ctrl
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        if tag == "Radio"
                            && let Some(ref rv) = radio_val
                        {
                            s.handle_fyre_action(
                                FyreUiAction::SelectValue { node_id: nid, value: rv.clone() },
                                tx,
                            );
                        } else {
                            s.handle_fyre_action(
                                FyreUiAction::ToggleChecked {
                                    node_id: nid,
                                    next_checked: !checked,
                                },
                                tx,
                            );
                        }
                    });
            }
            ctrl
        }
        "Slider" => {
            let min = node.attr("min").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
            let max = node.attr("max").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0);
            let step = node.attr("step").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.05);
            let val = match node.control_state.as_ref() {
                Some(FyreControlState::Numeric { value, .. }) => *value,
                _ => node.attr("value").and_then(|s| s.parse::<f64>().ok()).unwrap_or(min),
            }
            .clamp(min, max.max(min + 1e-6));
            let frac = ((val - min) / (max - min).max(1e-6)).clamp(0.0, 1.0) as f32;
            let next_down = (val - step).clamp(min, max);
            let next_up = (val + step).clamp(min, max);

            let mut dec_btn = row()
                .key(format!("{key}-dec"))
                .role("button")
                .label("Decrease slider")
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .fill(p.secondary_bg)
                .border(1.0, p.border)
                .child(text("−").color(p.text_primary));
            let mut inc_btn = row()
                .key(format!("{key}-inc"))
                .role("button")
                .label("Increase slider")
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .fill(p.secondary_bg)
                .border(1.0, p.border)
                .child(text("+").color(p.text_primary));
            let mut track_bar = row()
                .key(format!("{key}-track-fill-wrap"))
                .w_full()
                .h(8.0)
                .radius(999.0)
                .fill(p.secondary_bg)
                .border(1.0, p.border)
                .clip_soft(0.0);
            if frac > 0.001 {
                let mut fill_el = el()
                    .key(format!("{key}-fill"))
                    .h_full()
                    .w_frac(frac)
                    .radius(999.0)
                    .fill(p.accent);
                if !ctx.reduced_motion {
                    fill_el = fill_el.motion(Spring::new(0.18, 0.0)).animate_layout();
                }
                track_bar = track_bar.child(fill_el);
            }
            let mut track_hit = row()
                .key(format!("{key}-track"))
                .grow(1.0)
                .min_w(56.0)
                .h(24.0)
                .items_center()
                .child(track_bar);

            if !is_disabled {
                dec_btn = dec_btn
                    .focusable(true)
                    .hover_fill(p.secondary_hover)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        s.handle_fyre_action(
                            FyreUiAction::NumericValue {
                                node_id: nid,
                                value: next_down,
                                min: Some(min),
                                max: Some(max),
                                step: Some(step),
                            },
                            tx,
                        );
                    });
                inc_btn = inc_btn
                    .focusable(true)
                    .hover_fill(p.secondary_hover)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        s.handle_fyre_action(
                            FyreUiAction::NumericValue {
                                node_id: nid,
                                value: next_up,
                                min: Some(min),
                                max: Some(max),
                                step: Some(step),
                            },
                            tx,
                        );
                    });
                track_hit = track_hit.cursor(Cursor::Pointer).on_drag(
                    move |s: &mut S, drag: &mut Drag, tx: &mut Tx| {
                        if drag.cancelled || drag.w <= 1.0 {
                            return;
                        }
                        if matches!(drag.phase, Phase::Down | Phase::Move | Phase::Up) {
                            let t = f64::from((drag.x / drag.w).clamp(0.0, 1.0));
                            let raw = min + t * (max - min);
                            let snapped = if step > 0.0 {
                                let steps = ((raw - min) / step).round();
                                (min + steps * step).clamp(min, max)
                            } else {
                                raw.clamp(min, max)
                            };
                            s.handle_fyre_action(
                                FyreUiAction::NumericValue {
                                    node_id: nid,
                                    value: snapped,
                                    min: Some(min),
                                    max: Some(max),
                                    step: Some(step),
                                },
                                tx,
                            );
                        }
                    },
                );
            }

            row()
                .key(key)
                .role("slider")
                .range_value(val, min, max)
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(dec_btn)
                .child(track_hit)
                .child(inc_btn)
        }
        "Stepper" => {
            let min = node.attr("min").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
            let max = node.attr("max").and_then(|s| s.parse::<f64>().ok()).unwrap_or(100.0);
            let step = node.attr("step").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0);
            let val = match node.control_state.as_ref() {
                Some(FyreControlState::Numeric { value, .. }) => *value,
                _ => node.attr("value").and_then(|s| s.parse::<f64>().ok()).unwrap_or(min),
            }
            .clamp(min, max);
            let next_down = (val - step).clamp(min, max);
            let next_up = (val + step).clamp(min, max);

            row()
                .key(key)
                .role("spinbutton")
                .range_value(val, min, max)
                .items_center()
                .gap(8.0)
                .child(
                    row()
                        .key(format!("{key}-minus"))
                        .px(10.0)
                        .py(6.0)
                        .radius(6.0)
                        .fill(p.secondary_bg)
                        .border(1.0, p.border)
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            s.handle_fyre_action(
                                FyreUiAction::NumericValue {
                                    node_id: nid,
                                    value: next_down,
                                    min: Some(min),
                                    max: Some(max),
                                    step: Some(step),
                                },
                                tx,
                            );
                        })
                        .child(text("−").color(p.text_primary)),
                )
                .child(
                    text(format!("{val:.0}"))
                        .font(TextStyle::new(14.0, 600.0))
                        .color(p.text_primary),
                )
                .child(
                    row()
                        .key(format!("{key}-plus"))
                        .px(10.0)
                        .py(6.0)
                        .radius(6.0)
                        .fill(p.secondary_bg)
                        .border(1.0, p.border)
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            s.handle_fyre_action(
                                FyreUiAction::NumericValue {
                                    node_id: nid,
                                    value: next_up,
                                    min: Some(min),
                                    max: Some(max),
                                    step: Some(step),
                                },
                                tx,
                            );
                        })
                        .child(text("+").color(p.text_primary)),
                )
        }
        "Picker" | "SegmentedControl" => {
            let options: Vec<String> = node
                .attr("options")
                .unwrap_or("Metal,Vulkan,DX12")
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
            let current = match node.control_state.as_ref() {
                Some(FyreControlState::Selection(v)) if !v.is_empty() => v[0].clone(),
                _ => node
                    .attr("value")
                    .map(str::to_owned)
                    .or_else(|| options.first().cloned())
                    .unwrap_or_default(),
            };
            let mut seg = row()
                .key(key)
                .role(if tag == "SegmentedControl" { "tablist" } else { "combobox" })
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .padding(3.0)
                .radius(8.0)
                .fill(p.surface_alt)
                .border(1.0, p.border);
            for (i, opt) in options.into_iter().enumerate() {
                let active = opt == current;
                let opt_val = opt.clone();
                let tip_val = opt.clone();
                seg = seg.child(
                    row()
                        .key(format!("{key}-opt-{i}"))
                        .role("option")
                        .label(opt.clone())
                        .checked(active)
                        .focusable(!is_disabled)
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .justify_center()
                        .items_center()
                        .px(6.0)
                        .py(5.0)
                        .radius(6.0)
                        .fill(if active { p.accent } else { Color::TRANSPARENT })
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            s.handle_fyre_action(
                                FyreUiAction::SelectValue {
                                    node_id: nid,
                                    value: opt_val.clone(),
                                },
                                tx,
                            );
                        })
                        .child(
                            text(opt)
                                .min_w(0.0)
                                .shrink()
                                .truncate()
                                .help_when_truncated(tip_val)
                                .font(TextStyle::new(12.5, if active { 600.0 } else { 400.0 }))
                                .color(if active { p.accent_text } else { p.text_primary }),
                        ),
                );
            }
            seg
        }
        "ColorPicker" => {
            let swatches = ["#ff5a1f", "#38bdf8", "#10b981", "#f59e0b", "#818cf8"];
            let current = match node.control_state.as_ref() {
                Some(FyreControlState::Color(c)) if !c.is_empty() => c.as_str(),
                _ => node.attr("value").unwrap_or("#ff5a1f"),
            };
            let mut r = row().key(key).min_w(0.0).flex_wrap().items_center().gap(8.0);
            for (i, hex) in swatches.iter().enumerate() {
                let c = parse_color_str(hex).unwrap_or(p.accent);
                let active = hex.eq_ignore_ascii_case(current);
                let chosen = (*hex).to_owned();
                r = r.child(
                    el().key(format!("{key}-swatch-{i}"))
                        .role("radio")
                        .label((*hex).to_owned())
                        .checked(active)
                        .focusable(!is_disabled)
                        .size(24.0, 24.0)
                        .radius(999.0)
                        .fill(c)
                        .border(if active { 2.5 } else { 1.0 }, if active { p.text_primary } else { p.border })
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            s.handle_fyre_action(
                                FyreUiAction::SelectColor {
                                    node_id: nid,
                                    color: chosen.clone(),
                                },
                                tx,
                            );
                        }),
                );
            }
            let mut mono_ts = TextStyle::new(12.0, 600.0);
            mono_ts.family = Family::SystemMono;
            r = r.child(
                row()
                    .px(8.0)
                    .py(3.0)
                    .radius(6.0)
                    .fill(p.surface_alt)
                    .border(1.0, p.border)
                    .child(text(current.to_owned()).font(mono_ts).color(p.text_primary)),
            );
            r
        }
        "Field" => {
            let mut f = col().key(key).min_w(0.0).gap(6.0);
            if style.width.is_none() && attr_w.is_none() && !style.shrink {
                f = f.w_full();
            }
            if let Some(lbl) = node.attr("label") {
                f = f.child(
                    text(lbl.to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(p.text_primary)
                        .wrap(),
                );
            }
            f = f.children(children);
            if let Some(err) = node.attr("error") {
                f = f.child(
                    text(err.to_owned())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(p.destructive)
                        .wrap(),
                );
            } else if let Some(hint) = node.attr("hint") {
                f = f.child(
                    text(hint.to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(p.text_muted)
                        .wrap(),
                );
            }
            f
        }

        // =====================================================================
        // 5. INDICATORS, CHARTS, SHAPES & MEDIA (17)
        // =====================================================================
        "ProgressView" => {
            let (val, max) = match node.control_state.as_ref() {
                Some(FyreControlState::Numeric { value, max, .. }) => (
                    *value,
                    max.unwrap_or_else(|| {
                        node.attr("max").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0)
                    })
                    .max(1e-6),
                ),
                _ => (
                    node.attr("value").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
                    node.attr("max").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0).max(1e-6),
                ),
            };
            let frac = (val / max).clamp(0.0, 1.0) as f32;
            let mut bar = row()
                .key(key)
                .role("progressbar")
                .range_value(val, 0.0, max)
                .w_full()
                .min_w(0.0)
                .h(10.0)
                .radius(999.0)
                .fill(p.secondary_bg)
                .border(1.0, p.border)
                .clip_soft(0.0);
            if frac > 0.001 {
                let mut fill_el = el()
                    .key(format!("{key}-fill"))
                    .transition(Transition::none())
                    .h_full()
                    .w_frac(frac)
                    .radius(999.0)
                    .fill(p.accent);
                if !ctx.reduced_motion {
                    fill_el = fill_el.motion(Spring::new(0.24, 0.0)).animate_layout();
                }
                bar = bar.child(fill_el);
            }
            bar
        }
        "Gauge" => {
            let (val, min, max) = match node.control_state.as_ref() {
                Some(FyreControlState::Numeric { value, min, max, .. }) => (
                    *value,
                    min.unwrap_or_else(|| {
                        node.attr("min").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)
                    }),
                    max.unwrap_or_else(|| {
                        node.attr("max").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0)
                    }),
                ),
                _ => (
                    node.attr("value").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.5),
                    node.attr("min").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
                    node.attr("max").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0),
                ),
            };
            let frac = ((val - min) / (max - min).max(1e-6)).clamp(0.0, 1.0) as f32;
            let pct = (frac * 100.0).round() as i64;
            let lbl = node.attr("label").unwrap_or("Gauge");

            let sz = 28.0f32;
            let cx = sz * 0.5;
            let cy = sz * 0.5;
            let rad = 10.5f32;
            let mut ring_pts = Vec::with_capacity(37);
            for i in 0..=36 {
                let ang = -std::f32::consts::FRAC_PI_2 + (i as f32 / 36.0) * std::f32::consts::TAU;
                ring_pts.push([cx + rad * ang.cos(), cy + rad * ang.sin()]);
            }
            let mut sh = Shape::new().stroke(ring_pts, 3.0, p.border);
            if frac > 0.01 {
                let steps = ((frac * 36.0).ceil() as usize).max(2);
                let mut arc_path = Path::new();
                for i in 0..=steps {
                    let t = i as f32 / steps as f32;
                    let ang = -std::f32::consts::FRAC_PI_2 + t * frac * std::f32::consts::TAU;
                    let pt = [cx + rad * ang.cos(), cy + rad * ang.sin()];
                    arc_path = if i == 0 { arc_path.move_to(pt) } else { arc_path.line_to(pt) };
                }
                sh = sh.stroke_path(&arc_path, 3.2, LineCap::Round, p.accent);
            }

            row()
                .key(key)
                .role("meter")
                .range_value(val, min, max)
                .w_fit()
                .max_w_full()
                .px(12.0)
                .py(7.0)
                .radius(10.0)
                .gap(8.0)
                .items_center()
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .child(canvas(sh).size(sz, sz))
                .child(
                    text(format!("{pct}%"))
                        .font(TextStyle::new(15.0, 700.0))
                        .color(p.accent),
                )
                .child(
                    text(lbl.to_owned())
                        .font(TextStyle::new(12.5, 500.0))
                        .color(p.text_muted),
                )
        }
        "Spinner" => {
            let lbl = node.attr("label").unwrap_or("Loading…");
            let spin_sz = 16.0f32;
            let mut arc = icon(&SPINNER_ARC, spin_sz)
                .absolute(0.0, 0.0)
                .color(p.accent);
            if !ctx.reduced_motion {
                arc = arc.looping(LoopSpec::rotation(0.9).fps(30.0));
            }
            row()
                .key(key)
                .role("status")
                .w_fit()
                .max_w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(
                    el().size(spin_sz, spin_sz)
                        .child(
                            icon(&SPINNER_RING, spin_sz)
                                .absolute(0.0, 0.0)
                                .color(p.accent)
                                .opacity(0.24),
                        )
                        .child(arc),
                )
                .child(
                    text(lbl.to_owned())
                        .min_w(0.0)
                        .shrink()
                        .font(TextStyle::new(12.5, 500.0))
                        .color(p.text_muted)
                        .wrap(),
                )
        }
        "ContentUnavailableView" => {
            let title = node.attr("title").unwrap_or("Nothing to display");
            let desc = node.attr("description").unwrap_or("");
            col()
                .key(key)
                .w_full()
                .min_w(0.0)
                .padding(24.0)
                .gap(6.0)
                .radius(12.0)
                .items_center()
                .justify_center()
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(15.0, 600.0))
                        .color(p.text_primary)
                        .wrap(),
                )
                .child(
                    text(desc.to_owned())
                        .font(TextStyle::new(13.0, 400.0))
                        .color(p.text_muted)
                        .wrap(),
                )
        }
        "Rectangle" | "RoundedRectangle" | "Circle" | "Capsule" | "Ellipse" => {
            let w = attr_w.or_else(|| style.width.map(|v| v.to_px())).unwrap_or(72.0);
            let h = attr_h.or_else(|| style.height.map(|v| v.to_px())).unwrap_or(48.0);
            let fill_c = style.shape_fill.or(style.background).unwrap_or(p.accent);
            let stroke_c = style.shape_stroke.or(style.border_color);
            let stroke_w = style.shape_stroke_width.or(style.border_width).unwrap_or(2.0);
            if tag == "Ellipse" {
                let pad = stroke_w * 0.5 + 1.0;
                let cx = w * 0.5;
                let cy = h * 0.5;
                let rx = (w * 0.5 - pad).max(2.0);
                let ry = (h * 0.5 - pad).max(2.0);
                let steps = 56usize;
                let pts: Vec<[f32; 2]> = (0..steps)
                    .map(|i| {
                        let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                        [cx + rx * a.cos(), cy + ry * a.sin()]
                    })
                    .collect();
                let mut sh = Shape::new().fill(pts.clone(), fill_c);
                if let Some(sc) = stroke_c {
                    let mut closed = pts;
                    if let Some(&first) = closed.first() {
                        closed.push(first);
                    }
                    sh = sh.stroke(closed, stroke_w, sc);
                }
                canvas(sh).key(key).size(w, h)
            } else {
                let radius = match tag {
                    "Rectangle" => 0.0,
                    "RoundedRectangle" => node
                        .attr("cornerRadius")
                        .and_then(|s| s.parse::<f32>().ok())
                        .or(style.corner_radius)
                        .unwrap_or(12.0),
                    "Circle" | "Capsule" => 999.0,
                    _ => 0.0,
                };
                let mut shape_el = el().key(key).size(w, h).fill(fill_c).radius(radius);
                if let Some(sc) = stroke_c {
                    shape_el = shape_el.border(stroke_w, sc);
                }
                shape_el
            }
        }
        "Path" | "Canvas" | "Chart" => {
            let w = attr_w.or_else(|| style.width.map(|v| v.to_px())).unwrap_or(320.0);
            let h = attr_h.or_else(|| style.height.map(|v| v.to_px())).unwrap_or(132.0);
            let stroke_c = node
                .attr("stroke")
                .or_else(|| node.attr("color"))
                .and_then(parse_color_str)
                .or(style.shape_stroke)
                .unwrap_or(p.accent);
            let stroke_w = node
                .attr("strokeWidth")
                .and_then(|s| s.parse::<f32>().ok())
                .or(style.shape_stroke_width)
                .unwrap_or(2.5);
            let kind = node.attr("kind").unwrap_or(if tag == "Chart" { "bars" } else { "shapes" });
            let data: Vec<f32> = node
                .attr("data")
                .unwrap_or("0.38,0.74,0.56,0.92,0.68,0.85")
                .split(',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.05, 1.0))
                .collect();

            let mut sh = Shape::new();
            if kind == "bars" && !data.is_empty() {
                let pad = 12.0f32;
                let inner_w = (w - pad * 2.0).max(20.0);
                let inner_h = (h - pad * 2.0).max(20.0);
                let slot_w = inner_w / data.len() as f32;
                let bar_w = (slot_w * 0.68).max(8.0);
                for (i, &v) in data.iter().enumerate() {
                    let bh = inner_h * v;
                    let x0 = pad + i as f32 * slot_w + (slot_w - bar_w) * 0.5;
                    let y0 = h - pad - bh;
                    let c = if i % 2 == 0 { stroke_c } else { p.sky };
                    let rect_pts = vec![
                        [x0, y0],
                        [x0 + bar_w, y0],
                        [x0 + bar_w, h - pad],
                        [x0, h - pad],
                    ];
                    sh = sh.fill(rect_pts, c);
                }
            } else if tag == "Path" {
                let path = Path::new()
                    .move_to([12.0, h * 0.75])
                    .line_to([w * 0.32, h * 0.28])
                    .line_to([w * 0.62, h * 0.62])
                    .line_to([w - 14.0, h * 0.22]);
                sh = sh.stroke_path(&path, stroke_w, LineCap::Round, stroke_c);
            } else {
                // Vector polyline + diamond polygon on GPU canvas.
                let wave: Vec<[f32; 2]> = (0..28)
                    .map(|i| {
                        let t = i as f32 / 27.0;
                        let x = 14.0 + t * (w - 28.0);
                        let y = h * 0.5 + (t * std::f32::consts::TAU * 1.5).sin() * (h * 0.28);
                        [x, y]
                    })
                    .collect();
                sh = sh
                    .segment([12.0, h - 14.0], [w - 12.0, h - 14.0], 1.5, LineCap::Round, p.border)
                    .stroke(wave, stroke_w, stroke_c);
            }

            canvas(sh)
                .key(key)
                .size(w, h)
                .radius(10.0)
                .fill(p.surface_alt)
                .border(1.0, p.border)
        }
        "Image" | "Svg" => {
            let src = node.attr("src").unwrap_or("");
            let w = attr_w.or_else(|| style.width.map(|v| v.to_px())).unwrap_or(64.0);
            let h = attr_h.or_else(|| style.height.map(|v| v.to_px())).unwrap_or(64.0);
            let fit = style.object_fit.map_or(SurfaceFit::Fit, |f| f.to_rune());
            match ctx.images.load_sync(src) {
                LoadedImage::Ready { image, .. } => el()
                    .key(key)
                    .size(w, h)
                    .pixels_fit(image.pixels(), fit)
                    .radius(style.corner_radius.unwrap_or(6.0)),
                LoadedImage::Failed(reason) => {
                    ctx.diagnostics.push(
                        FyreDiagnostic::warning(
                            diag_codes::ATTR_SANITIZED,
                            format!("Failed loading <{tag} src='{src}'>: {reason}"),
                        )
                        .with_node(nid),
                    );
                    col()
                        .key(key)
                        .size(w, h)
                        .radius(8.0)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .items_center()
                        .justify_center()
                        .child(text("Image unavailable").font(TextStyle::new(11.0, 400.0)).color(p.text_muted))
                }
            }
        }
        "AsyncImage" => render_async_image::<S>(store, node, key, style, attr_w, attr_h, ctx),
        "Symbol" | "Icon" => {
            let name = node.attr("name").unwrap_or("✦");
            let glyph = match name {
                "flame" | "fyre" => "🔥",
                "sparkles" => "✨",
                "bolt" => "⚡",
                "check" | "checkmark" => "✓",
                "warning" => "⚠",
                "info" => "ℹ",
                other => other,
            };
            let sz = node
                .attr("size")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(16.0);
            let col_c = node
                .attr("color")
                .and_then(parse_color_str)
                .or(style.foreground)
                .unwrap_or(p.accent);
            text(glyph.to_owned())
                .key(key)
                .font(TextStyle::new(sz, 600.0))
                .color(col_c)
        }

        // =====================================================================
        // 6. NAVIGATION, TABS & OVERLAYS (15)
        // =====================================================================
        "TabView" => render_tab_view::<S>(store, node, key, ctx),
        "Tab" => col().key(key).w_full().children(children),
        "DisclosureGroup" => {
            let title = node.attr("title").unwrap_or("Details");
            let expanded = if node.control_state_explicit {
                match node.control_state.as_ref() {
                    Some(FyreControlState::Checked(b)) => *b,
                    _ => node
                        .attr("isExpanded")
                        .or_else(|| node.attr("expanded"))
                        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1"),
                }
            } else if node.attr("isExpanded").is_some() || node.attr("checked").is_some() {
                match node.control_state.as_ref() {
                    Some(FyreControlState::Checked(b)) => *b,
                    _ => false,
                }
            } else {
                node.attr("expanded")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
                    || matches!(node.control_state.as_ref(), Some(FyreControlState::Checked(true)))
            };
            let arrow = if expanded { "▾" } else { "▸" };
            let mut box_el = col()
                .key(key)
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .padding(12.0)
                .radius(10.0)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .child(
                    row()
                        .key(format!("{key}-toggle"))
                        .role("button")
                        .label(title.to_owned())
                        .expanded(expanded)
                        .focusable(true)
                        .w_full()
                        .min_w(0.0)
                        .items_center()
                        .gap(8.0)
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            s.handle_fyre_action(
                                FyreUiAction::ToggleChecked {
                                    node_id: nid,
                                    next_checked: !expanded,
                                },
                                tx,
                            );
                        })
                        .child(text(arrow).color(p.accent))
                        .child(
                            text(title.to_owned())
                                .min_w(0.0)
                                .shrink()
                                .font(TextStyle::new(13.5, 600.0))
                                .color(p.text_primary)
                                .wrap(),
                        ),
                );
            if expanded {
                box_el = box_el.children(children);
            }
            box_el
        }
        "Menu" | "Popover" => {
            let title = node.attr("title").unwrap_or(tag);
            let open = node
                .attr("open")
                .or_else(|| node.attr("isPresented"))
                .is_some_and(|v| v.eq_ignore_ascii_case("true"));
            let mut m = col()
                .key(key)
                .gap(6.0)
                .padding(10.0)
                .radius(10.0)
                .fill(p.surface_bg)
                .border(1.0, p.border)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(p.text_primary),
                );
            if open {
                m = m.children(children);
            }
            m
        }
        "Sheet" | "FullScreenCover" => {
            let presented = node
                .attr("isPresented")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"));
            if !presented {
                return el().key(key).w(0.0).h(0.0);
            }
            let title = node.attr("title").unwrap_or(tag);
            col()
                .key(key)
                .role("dialog")
                .label(title.to_owned())
                .w_full()
                .padding(16.0)
                .gap(10.0)
                .radius(12.0)
                .fill(p.surface_bg)
                .border(1.0, p.accent)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            text(title.to_owned())
                                .font(TextStyle::new(15.0, 700.0))
                                .color(p.text_primary),
                        )
                        .child(
                            row()
                                .key(format!("{key}-dismiss"))
                                .role("button")
                                .label("Dismiss")
                                .px(10.0)
                                .py(4.0)
                                .radius(6.0)
                                .fill(p.secondary_bg)
                                .cursor(Cursor::Pointer)
                                .on_press(move |s: &mut S, tx: &mut Tx| {
                                    s.handle_fyre_action(FyreUiAction::DismissModal(nid), tx);
                                })
                                .child(text("Dismiss").color(p.text_primary)),
                        ),
                )
                .children(children)
        }
        "Alert" | "Dialog" | "Toast" => {
            let title = node.attr("title").unwrap_or(tag);
            let msg = node.attr("message").unwrap_or("");
            let border_c = match node.attr("variant") {
                Some("destructive") | Some("error") => p.destructive,
                Some("success") => p.success,
                Some("warning") => p.warning,
                _ => p.border,
            };
            let mut c = col()
                .key(key)
                .role(if tag == "Alert" { "alert" } else { "status" })
                .padding(12.0)
                .gap(4.0)
                .radius(10.0)
                .fill(p.surface_alt)
                .border(1.0, border_c)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(p.text_primary),
                );
            if !msg.is_empty() {
                c = c.child(
                    text(msg.to_owned())
                        .font(TextStyle::new(12.5, 400.0))
                        .color(p.text_muted)
                        .wrap(),
                );
            }
            c.children(children)
        }
        "Tooltip" => {
            let tip = node.attr("content").unwrap_or("");
            let mut c = col().key(key).w_fit().max_w_full().min_w(0.0).children(children);
            if !tip.is_empty() {
                c = c.help(tip.to_owned()).description(tip.to_owned());
            }
            c
        }

        // =====================================================================
        // 7. ANIMATIONS & SPRINGS (3) — HONORING `reduced_motion`
        // =====================================================================
        "AnimatedBox" | "PhaseAnimator" | "KeyframeAnimator" => {
            let mut anim_el = col()
                .key(key)
                .items_center()
                .justify_center()
                .children(children);
            if !ctx.reduced_motion {
                anim_el = anim_el.motion(Spring::new(0.28, 0.0)).animate_layout();
            }
            anim_el
        }

        _ => col().key(key).children(children),
    }
}

fn render_table<S: FyreRuneState>(
    store: &FyreNodeStore,
    table_node: &FyreNode,
    key: &str,
    ctx: &mut RenderCtx<'_>,
) -> El {
    let p = ctx.palette;
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<FyreNodeId> = Vec::new();

    for &child_id in &table_node.children {
        if let Some(child) = store.get(child_id) {
            if child.tag == "TableColumn" {
                if columns.len() < MAX_TABLE_COLUMNS {
                    columns.push(child.attr("title").unwrap_or("Column").to_owned());
                } else {
                    ctx.diagnostics.push(
                        FyreDiagnostic::warning(
                            diag_codes::VIEW_CONSTRAINT,
                            format!("Table exceeded {MAX_TABLE_COLUMNS}-column limit (FYRE-VIEW-002)"),
                        )
                        .with_node(child_id),
                    );
                }
            } else if child.tag == "TableRow" {
                rows.push(child_id);
            }
        }
    }

    let col_count = columns.len().max(1);
    let tracks: Vec<GridTrack> = (0..col_count).map(|_| GridTrack::new(0.0, 1.0)).collect();

    let mut table = col()
        .key(key)
        .role("table")
        .w_full()
        .min_w(0.0)
        .radius(10.0)
        .border(1.0, p.border)
        .fill(p.surface_bg)
        .clip_soft(0.0);

    if !columns.is_empty() {
        let mut hdr = el()
            .w_full()
            .min_w(0.0)
            .grid_columns(&tracks)
            .gaps(0.0, 10.0)
            .px(12.0)
            .py(8.0)
            .fill(p.surface_alt)
            .border(1.0, p.border);
        for title in columns {
            hdr = hdr.child(
                text(title)
                    .min_w(0.0)
                    .font(TextStyle::new(12.0, 700.0))
                    .color(p.text_muted)
                    .wrap(),
            );
        }
        table = table.child(hdr);
    }

    for (r_idx, row_id) in rows.into_iter().enumerate() {
        let Some(row_node) = store.get(row_id) else {
            continue;
        };
        let mut r_grid = el()
            .key(node_element_key(row_id, row_node.dom_id()))
            .role("row")
            .w_full()
            .min_w(0.0)
            .grid_columns(&tracks)
            .gaps(0.0, 10.0)
            .items_center()
            .px(12.0)
            .py(8.0)
            .fill(if r_idx % 2 == 1 { p.surface_alt } else { p.surface_bg });
        for &cell_id in row_node.children.iter().take(col_count) {
            let cell_el = render_subtree_from_node::<S>(store, cell_id, ctx);
            r_grid = r_grid.child(row().min_w(0.0).items_center().child(cell_el));
        }
        table = table.child(r_grid);
    }

    table
}

fn render_tab_view<S: FyreRuneState>(
    store: &FyreNodeStore,
    tabview_node: &FyreNode,
    key: &str,
    ctx: &mut RenderCtx<'_>,
) -> El {
    let p = ctx.palette;
    let nid = tabview_node.id;
    let selected = match tabview_node.control_state.as_ref() {
        Some(FyreControlState::Selection(v)) if !v.is_empty() => v[0].clone(),
        _ => tabview_node.attr("selected").unwrap_or("0").to_owned(),
    };

    let mut tabs: Vec<(String, String, FyreNodeId)> = Vec::new();
    for (idx, &cid) in tabview_node.children.iter().enumerate() {
        if let Some(child) = store.get(cid)
            && child.tag == "Tab"
        {
            let val = child
                .attr("value")
                .map(str::to_owned)
                .unwrap_or_else(|| idx.to_string());
            let title = child
                .attr("title")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Tab {}", idx + 1));
            tabs.push((val, title, cid));
        }
    }

    let mut strip = row()
        .role("tablist")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .gap(6.0)
        .padding(6.0)
        .fill(p.surface_alt)
        .border(1.0, p.border)
        .radius(10.0);

    let mut active_tab_id = tabs.first().map(|t| t.2);
    for (idx, (val, title, tab_cid)) in tabs.iter().enumerate() {
        let is_active = *val == selected || (selected.is_empty() && idx == 0);
        if is_active {
            active_tab_id = Some(*tab_cid);
        }
        let target_val = val.clone();
        strip = strip.child(
            row()
                .key(format!("{key}-tab-{val}"))
                .role("tab")
                .checked(is_active)
                .focusable(true)
                .label(title.clone())
                .px(12.0)
                .py(6.0)
                .radius(6.0)
                .fill(if is_active { p.accent } else { Color::TRANSPARENT })
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    s.handle_fyre_action(
                        FyreUiAction::SelectValue {
                            node_id: nid,
                            value: target_val.clone(),
                        },
                        tx,
                    );
                })
                .child(
                    text(title.clone())
                        .font(TextStyle::new(13.0, if is_active { 600.0 } else { 500.0 }))
                        .color(if is_active { p.accent_text } else { p.text_primary }),
                ),
        );
    }

    let mut container = col().key(key).w_full().gap(10.0).child(strip);
    if let Some(active_id) = active_tab_id {
        if let Some(tab_node) = store.get(active_id) {
            let mut panel = col().role("tabpanel").w_full();
            for &child_id in &tab_node.children {
                panel = panel.child(render_subtree_from_node::<S>(store, child_id, ctx));
            }
            container = container.child(panel);
        }
    }
    container
}

fn render_async_image<S: FyreRuneState>(
    store: &FyreNodeStore,
    node: &FyreNode,
    key: &str,
    style: &RuneResolvedStyle,
    attr_w: Option<f32>,
    attr_h: Option<f32>,
    ctx: &mut RenderCtx<'_>,
) -> El {
    let p = ctx.palette;
    let src = node.attr("src").unwrap_or("");
    let forced_phase = node.attr("phase").and_then(|ph| match ph {
        "empty" => Some(AsyncImagePhase::Empty),
        "success" => Some(AsyncImagePhase::Success),
        "failure" => Some(AsyncImagePhase::Failure),
        _ => None,
    });

    let loaded = if forced_phase == Some(AsyncImagePhase::Failure) || src.is_empty() {
        LoadedImage::Failed("missing src".to_owned())
    } else {
        ctx.images.load_sync(src)
    };

    let phase = forced_phase.unwrap_or(match &loaded {
        LoadedImage::Ready { .. } => AsyncImagePhase::Success,
        LoadedImage::Failed(_) => AsyncImagePhase::Failure,
    });

    let wanted_slot = match phase {
        AsyncImagePhase::Empty => "phase.empty",
        AsyncImagePhase::Success => "phase.success",
        AsyncImagePhase::Failure => "phase.failure",
    };

    let mut slot_el: Option<El> = None;
    for &cid in &node.children {
        if let Some(child) = store.get(cid)
            && (child.tag.eq_ignore_ascii_case("template") || child.tag == "Template")
            && child.attr("name") == Some(wanted_slot)
        {
            let mut slot_col = col().gap(6.0);
            for &gc in &child.children {
                slot_col = slot_col.child(render_subtree_from_node::<S>(store, gc, ctx));
            }
            slot_el = Some(slot_col);
            break;
        }
    }

    let mut box_el = col().key(key).gap(6.0);
    if let LoadedImage::Ready { image, .. } = loaded
        && phase == AsyncImagePhase::Success
    {
        let w = attr_w.unwrap_or(72.0);
        let h = attr_h.unwrap_or(54.0);
        let fit = style.object_fit.map_or(SurfaceFit::Fit, |f| f.to_rune());
        box_el = box_el.child(el().size(w, h).pixels_fit(image.pixels(), fit).radius(6.0));
    }
    if let Some(slot) = slot_el {
        box_el = box_el.child(slot);
    } else if phase == AsyncImagePhase::Failure {
        box_el = box_el.child(
            text("AsyncImage failure")
                .font(TextStyle::new(12.0, 400.0))
                .color(p.text_muted),
        );
    }
    box_el
}

fn render_fault_isolated_placeholder(
    key: &str,
    tag: &str,
    reason: &str,
    p: RuneThemePalette,
) -> El {
    row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .padding(10.0)
        .radius(8.0)
        .gap(8.0)
        .items_center()
        .fill(p.surface_alt)
        .border(1.0, p.warning)
        .child(
            text("⚠")
                .font(TextStyle::new(14.0, 700.0))
                .color(p.warning),
        )
        .child(
            text(format!("<{tag}> fault isolated (FYRE-VIEW-001): {reason}"))
                .min_w(0.0)
                .shrink()
                .font(TextStyle::new(12.0, 500.0))
                .color(p.text_primary)
                .wrap(),
        )
}
