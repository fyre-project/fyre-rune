//! Zero-copy flat-indexed node store (`FyreNodeStore`), atomic `RenderCommit` application
//! with rollback, monotonic `edit_revision` wraparound (`u64::MAX -> 1`), unidirectional
//! `FyreTextDraftState` reconciliation, and 100% iterative subtree ingestion/traversal/drop
//! safe to 2,000+ depth on a 1 MiB stack (`SPEC.md` §4, §5, §10).

use std::collections::{BTreeMap, HashMap, HashSet};

use fyre_bridge::{
    FyreControlState, FyreDiagnostic, FyreInteractionStates, FyreNodeId, FyreNodeKind,
    FyreScrollAnchor, FyreSubtreeNode, RenderCommit, RenderOp, diag_codes,
};

/// Maximum node count accepted per document to guard against unbounded allocation.
pub const MAX_STORE_NODES: usize = 250_000;

/// Pending imperative scroll request queued by `RenderOp::ScrollTo` or `RenderOp::ScrollIntoView`.
#[derive(Debug, Clone, PartialEq)]
pub enum PendingScrollRequest {
    ScrollTo { node_id: FyreNodeId, x: f64, y: f64, animated: bool },
    ScrollIntoView { node_id: FyreNodeId, anchor: FyreScrollAnchor, animated: bool },
}

/// Strictly unidirectional client text draft state (`SPEC.md` §4.4).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FyreTextDraftState {
    pub text: String,
    pub selection_start_utf16: u32,
    pub selection_end_utf16: u32,
    pub local_edit_revision: u64,
    pub acknowledged_edit_revision: u64,
}

impl FyreTextDraftState {
    #[must_use]
    pub fn from_committed(text: &str) -> Self {
        let len_u16 = utf16_len(text);
        Self {
            text: text.to_owned(),
            selection_start_utf16: len_u16,
            selection_end_utf16: len_u16,
            local_edit_revision: 0,
            acknowledged_edit_revision: 0,
        }
    }

    /// Advances the local draft monotonically (`u64::MAX -> 1`, never 0) and returns the new revision.
    pub fn record_local_edit(&mut self, next_text: String, sel_start: u32, sel_end: u32) -> u64 {
        let rev = next_edit_revision(self.local_edit_revision);
        let max_u16 = utf16_len(&next_text);
        self.text = next_text;
        self.selection_start_utf16 = sel_start.min(max_u16);
        self.selection_end_utf16 = sel_end.min(max_u16);
        self.local_edit_revision = rev;
        rev
    }

    /// Reconciles an incoming host `SetControlState { state, acknowledged_edit_revision }`:
    /// - `acknowledged_edit_revision == 0`: authoritative server override (always apply immediately).
    /// - `acknowledged_edit_revision > 0`: echoes client's `edit_revision`; stale echoes never
    ///   clobber newer in-flight keystrokes or caret offsets.
    pub fn reconcile_server_state(
        &mut self,
        state: &FyreControlState,
        acknowledged_edit_revision: u64,
    ) {
        if acknowledged_edit_revision == 0 {
            // Authoritative server override resets local draft immediately.
            if let FyreControlState::Text { value, selection_start, selection_end } = state {
                self.text = value.clone();
                let max_u16 = utf16_len(&self.text);
                self.selection_start_utf16 = selection_start
                    .map(|s| s.max(0) as u32)
                    .unwrap_or(self.selection_start_utf16)
                    .min(max_u16);
                self.selection_end_utf16 = selection_end
                    .map(|e| e.max(0) as u32)
                    .unwrap_or(self.selection_end_utf16)
                    .min(max_u16);
                self.acknowledged_edit_revision = self.local_edit_revision;
            }
            return;
        }

        if is_newer_revision(acknowledged_edit_revision, self.acknowledged_edit_revision) {
            self.acknowledged_edit_revision = acknowledged_edit_revision;
        }

        // Only apply echoed server text once no newer unacknowledged local edit is in flight.
        let in_flight = self.local_edit_revision != 0
            && is_newer_revision(self.local_edit_revision, self.acknowledged_edit_revision);
        if !in_flight
            && let FyreControlState::Text { value, selection_start, selection_end } = state
        {
            self.text = value.clone();
            let max_u16 = utf16_len(&self.text);
            if let Some(s) = selection_start {
                self.selection_start_utf16 = (*s).max(0).min(max_u16 as i32) as u32;
            } else {
                self.selection_start_utf16 = self.selection_start_utf16.min(max_u16);
            }
            if let Some(e) = selection_end {
                self.selection_end_utf16 = (*e).max(0).min(max_u16 as i32) as u32;
            } else {
                self.selection_end_utf16 = self.selection_end_utf16.min(max_u16);
            }
        }
    }
}

/// Computes the next monotonic edit revision, wrapping `u64::MAX -> 1` (0 is reserved for server override).
#[inline]
#[must_use]
pub const fn next_edit_revision(current: u64) -> u64 {
    if current == u64::MAX { 1 } else { current + 1 }
}

/// Wraparound-safe comparison returning `true` when `candidate` is strictly newer than `baseline`.
#[inline]
#[must_use]
pub const fn is_newer_revision(candidate: u64, baseline: u64) -> bool {
    if candidate == 0 || candidate == baseline {
        return false;
    }
    if baseline == 0 {
        return true;
    }
    let diff = candidate.wrapping_sub(baseline);
    diff < (u64::MAX / 2)
}

/// Computes UTF-16 code-unit length of a UTF-8 string (`SPEC.md` §4.4).
#[inline]
#[must_use]
pub fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count().min(u32::MAX as usize) as u32
}

/// Converts a UTF-8 byte offset to a UTF-16 code-unit offset.
#[must_use]
pub fn byte_offset_to_utf16(s: &str, byte_offset: usize) -> u32 {
    let clamped = byte_offset.min(s.len());
    let valid_end = (0..=clamped)
        .rev()
        .find(|&idx| s.is_char_boundary(idx))
        .unwrap_or(0);
    s[..valid_end].encode_utf16().count().min(u32::MAX as usize) as u32
}

/// Converts a UTF-16 code-unit offset to a valid UTF-8 byte offset.
#[must_use]
pub fn utf16_to_byte_offset(s: &str, utf16_offset: u32) -> usize {
    let mut seen = 0u32;
    for (byte_idx, ch) in s.char_indices() {
        if seen >= utf16_offset {
            return byte_idx;
        }
        seen = seen.saturating_add(ch.len_utf16() as u32);
    }
    s.len()
}

/// Single node inside [`FyreNodeStore`].
#[derive(Debug, Clone, PartialEq)]
pub struct FyreNode {
    pub id: FyreNodeId,
    pub kind: FyreNodeKind,
    pub tag: String,
    pub parent: Option<FyreNodeId>,
    pub children: Vec<FyreNodeId>,
    pub attributes: BTreeMap<String, String>,
    pub text: String,
    pub inline_style: Option<String>,
    pub resolved_styles: Vec<String>,
    pub control_state: Option<FyreControlState>,
    /// `true` once an explicit `RenderOp::SetControlState` has mutated `control_state`.
    pub control_state_explicit: bool,
    pub interaction_states: FyreInteractionStates,
    pub text_draft: Option<FyreTextDraftState>,
}

impl FyreNode {
    #[must_use]
    pub fn new(id: FyreNodeId, kind: FyreNodeKind, tag: String) -> Self {
        Self {
            id,
            kind,
            tag,
            parent: None,
            children: Vec::new(),
            attributes: BTreeMap::new(),
            text: String::new(),
            inline_style: None,
            resolved_styles: Vec::new(),
            control_state: None,
            control_state_explicit: false,
            interaction_states: FyreInteractionStates::default(),
            text_draft: None,
        }
    }

    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }

    #[must_use]
    pub fn dom_id(&self) -> Option<&str> {
        self.attr("id")
    }

    #[must_use]
    pub fn effective_inline_style(&self) -> Option<&str> {
        self.inline_style
            .as_deref()
            .or_else(|| self.attr("style"))
    }
}

/// Flat hash-indexed VML node store supporting atomic `RenderCommit` transactions and
/// strictly iterative (zero-recursion) ingestion/traversal/drop (`SPEC.md` §4.2).
#[derive(Debug, Clone, Default)]
pub struct FyreNodeStore {
    root_id: Option<FyreNodeId>,
    nodes: HashMap<FyreNodeId, FyreNode>,
    focused_node: Option<FyreNodeId>,
    pending_scrolls: Vec<PendingScrollRequest>,
    last_sequence: u64,
    pub frozen: bool,
}

impl FyreNodeStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a [`FyreNodeStore`] directly from a [`FyreSubtreeNode`] (e.g., lifecycle template)
    /// using strictly iterative heap-stack traversal (safe to 2,000+ depth).
    #[must_use]
    pub fn from_subtree(root: &FyreSubtreeNode) -> Self {
        let mut store = Self::new();
        let _ = store.ingest_subtree_iterative(root, None);
        store.root_id = Some(root.id);
        store
    }

    #[must_use]
    pub const fn root_id(&self) -> Option<FyreNodeId> {
        self.root_id
    }

    #[must_use]
    pub const fn focused_node(&self) -> Option<FyreNodeId> {
        self.focused_node
    }

    #[must_use]
    pub const fn last_sequence(&self) -> u64 {
        self.last_sequence
    }

    #[must_use]
    pub fn get(&self, id: FyreNodeId) -> Option<&FyreNode> {
        self.nodes.get(&id)
    }

    #[must_use]
    pub fn get_mut(&mut self, id: FyreNodeId) -> Option<&mut FyreNode> {
        self.nodes.get_mut(&id)
    }

    #[must_use]
    pub fn nodes(&self) -> &HashMap<FyreNodeId, FyreNode> {
        &self.nodes
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn drain_pending_scrolls(&mut self) -> Vec<PendingScrollRequest> {
        std::mem::take(&mut self.pending_scrolls)
    }

    /// Finds the first node matching an `id="..."` attribute.
    #[must_use]
    pub fn find_by_dom_id(&self, dom_id: &str) -> Option<FyreNodeId> {
        self.nodes
            .values()
            .find(|n| n.attr("id") == Some(dom_id))
            .map(|n| n.id)
    }

    /// Collects all text content of `node_id` and its text descendants strictly iteratively.
    #[must_use]
    pub fn collect_text_iterative(&self, node_id: FyreNodeId) -> String {
        let mut out = String::new();
        let mut stack = vec![node_id];
        let mut visited = HashSet::new();
        while let Some(curr) = stack.pop() {
            if !visited.insert(curr) {
                continue;
            }
            if let Some(node) = self.nodes.get(&curr) {
                if node.kind == FyreNodeKind::Text {
                    out.push_str(&node.text);
                } else {
                    for &child in node.children.iter().rev() {
                        stack.push(child);
                    }
                }
            }
        }
        out
    }

    /// Returns the maximum nesting depth from `root_id` computed strictly iteratively.
    #[must_use]
    pub fn max_depth_iterative(&self) -> usize {
        let Some(root) = self.root_id else {
            return 0;
        };
        let mut max_depth = 0usize;
        let mut stack = vec![(root, 1usize)];
        let mut visited = HashSet::new();
        while let Some((id, depth)) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            max_depth = max_depth.max(depth);
            if let Some(node) = self.nodes.get(&id) {
                for &child in &node.children {
                    stack.push((child, depth + 1));
                }
            }
        }
        max_depth
    }

    /// Freezes a snapshot for back/forward LRU history (suppressing interactive mutations).
    #[must_use]
    pub fn frozen_snapshot(&self) -> Self {
        let mut snap = self.clone();
        snap.frozen = true;
        snap.pending_scrolls.clear();
        snap
    }

    pub fn clear(&mut self) {
        self.root_id = None;
        self.nodes.clear();
        self.focused_node = None;
        self.pending_scrolls.clear();
    }

    /// Seeds `last_sequence` for deterministic `u64::MAX -> 1` wraparound conformance tests.
    pub fn seed_sequence(&mut self, seq: u64) {
        self.last_sequence = seq;
    }

    /// Applies an entire [`RenderCommit`] atomically (`SPEC.md` §4.2):
    /// - `sequence == 0`: rejected with `FYRE-BRIDGE-001` and zero mutation.
    /// - Duplicate sequence (`last_sequence > 0 && sequence == last_sequence`): idempotent no-op.
    /// - Sequence gap (`last_sequence > 0 && sequence != next_edit_revision(last_sequence)`):
    ///   rejected with `FYRE-BRIDGE-001` and zero mutation (`u64::MAX` wraps to `1`).
    /// - Any op failure rolls back the entire staged commit untouched.
    pub fn apply_commit(&mut self, commit: &RenderCommit) -> Result<(), FyreDiagnostic> {
        if commit.sequence == 0 {
            return Err(FyreDiagnostic::error(
                diag_codes::BRIDGE_PROTOCOL,
                "RenderCommit sequence 0 is reserved/invalid",
            ));
        }
        if self.last_sequence > 0 {
            if commit.sequence == self.last_sequence {
                return Ok(());
            }
            let expected = next_edit_revision(self.last_sequence);
            if commit.sequence != expected {
                return Err(FyreDiagnostic::error(
                    diag_codes::BRIDGE_PROTOCOL,
                    format!(
                        "RenderCommit sequence gap: expected {expected}, got {} (resync required)",
                        commit.sequence
                    ),
                ));
            }
        }
        let mut staged = self.clone();
        for op in &commit.ops {
            staged.apply_single_op(op, &commit.style_table)?;
        }
        staged.last_sequence = commit.sequence;
        *self = staged;
        Ok(())
    }

    fn apply_single_op(
        &mut self,
        op: &RenderOp,
        style_table: &[String],
    ) -> Result<(), FyreDiagnostic> {
        match op {
            RenderOp::ReplaceRoot { root } => {
                self.clear();
                self.ingest_subtree_iterative(root, None)?;
                self.root_id = Some(root.id);
                Ok(())
            }
            RenderOp::InsertSubtree { parent_id, previous_sibling_id, node } => {
                if !self.nodes.contains_key(parent_id) {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("InsertSubtree references unknown parent {}", parent_id.0),
                        )
                        .with_node(*parent_id),
                    );
                }
                if let Some(prev) = previous_sibling_id {
                    let parent_node = &self.nodes[parent_id];
                    if !parent_node.children.contains(prev) {
                        return Err(
                            FyreDiagnostic::error(
                                diag_codes::BRIDGE_PROTOCOL,
                                format!(
                                    "InsertSubtree previous_sibling {} is not a child of parent {}",
                                    prev.0, parent_id.0
                                ),
                            )
                            .with_node(*prev),
                        );
                    }
                }
                let root_child_id = node.id;
                self.ingest_subtree_iterative(node, Some(*parent_id))?;
                if let Some(parent) = self.nodes.get_mut(parent_id) {
                    parent.children.retain(|&c| c != root_child_id);
                    match previous_sibling_id {
                        Some(prev) => {
                            if let Some(pos) = parent.children.iter().position(|&c| c == *prev) {
                                parent.children.insert(pos + 1, root_child_id);
                            } else {
                                parent.children.push(root_child_id);
                            }
                        }
                        None => parent.children.insert(0, root_child_id),
                    }
                }
                Ok(())
            }
            RenderOp::RemoveNode { node_id } => {
                if !self.nodes.contains_key(node_id) {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("RemoveNode references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                }
                self.remove_subtree_iterative(*node_id);
                Ok(())
            }
            RenderOp::SetAttribute { node_id, name, value } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("SetAttribute references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                node.attributes.insert(name.clone(), value.clone());
                if name == "style" {
                    node.inline_style = Some(value.clone());
                } else if name == "value" {
                    match &mut node.text_draft {
                        Some(draft) => {
                            let st = FyreControlState::Text {
                                value: value.clone(),
                                selection_start: None,
                                selection_end: None,
                            };
                            draft.reconcile_server_state(&st, 0);
                        }
                        None => {
                            node.text_draft = Some(FyreTextDraftState::from_committed(value));
                        }
                    }
                }
                Ok(())
            }
            RenderOp::RemoveAttribute { node_id, name } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("RemoveAttribute references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                node.attributes.remove(name);
                if name == "style" {
                    node.inline_style = None;
                }
                Ok(())
            }
            RenderOp::SetText { node_id, text } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("SetText references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                node.text = text.clone();
                Ok(())
            }
            RenderOp::SetControlState { node_id, state, acknowledged_edit_revision } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("SetControlState references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                node.control_state = Some(state.clone());
                node.control_state_explicit = true;
                if let FyreControlState::Text { .. } = state {
                    let draft = node.text_draft.get_or_insert_with(|| {
                        FyreTextDraftState::from_committed(
                            node.attributes.get("value").map_or("", String::as_str),
                        )
                    });
                    draft.reconcile_server_state(state, *acknowledged_edit_revision);
                }
                Ok(())
            }
            RenderOp::SetFocus { node_id } => {
                if let Some(target) = node_id
                    && !self.nodes.contains_key(target)
                {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("SetFocus references unknown node {}", target.0),
                        )
                        .with_node(*target),
                    );
                }
                self.focused_node = *node_id;
                Ok(())
            }
            RenderOp::SetInteractionStates { node_id, states } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("SetInteractionStates references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                node.interaction_states = *states;
                Ok(())
            }
            RenderOp::ScrollTo { node_id, x, y, animated } => {
                if !self.nodes.contains_key(node_id) {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("ScrollTo references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                }
                self.pending_scrolls.push(PendingScrollRequest::ScrollTo {
                    node_id: *node_id,
                    x: *x,
                    y: *y,
                    animated: *animated,
                });
                Ok(())
            }
            RenderOp::ScrollIntoView { node_id, anchor, animated } => {
                if !self.nodes.contains_key(node_id) {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("ScrollIntoView references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                }
                self.pending_scrolls.push(PendingScrollRequest::ScrollIntoView {
                    node_id: *node_id,
                    anchor: *anchor,
                    animated: *animated,
                });
                Ok(())
            }
            RenderOp::SetResolvedStyles { node_id, statements } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("SetResolvedStyles references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                node.resolved_styles = statements.clone().unwrap_or_default();
                Ok(())
            }
            RenderOp::SetInternedStyles { node_id, style_indices } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("SetInternedStyles references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                let mut resolved = Vec::with_capacity(style_indices.len());
                for &idx in style_indices {
                    let Some(stmt) = style_table.get(idx) else {
                        return Err(
                            FyreDiagnostic::error(
                                diag_codes::BRIDGE_PROTOCOL,
                                format!("SetInternedStyles index {idx} out of bounds (len {})", style_table.len()),
                            )
                            .with_node(*node_id),
                        );
                    };
                    resolved.push(stmt.clone());
                }
                node.resolved_styles = resolved;
                Ok(())
            }
            RenderOp::ClearStyles { node_id } => {
                let Some(node) = self.nodes.get_mut(node_id) else {
                    return Err(
                        FyreDiagnostic::error(
                            diag_codes::BRIDGE_PROTOCOL,
                            format!("ClearStyles references unknown node {}", node_id.0),
                        )
                        .with_node(*node_id),
                    );
                };
                node.resolved_styles.clear();
                Ok(())
            }
        }
    }

    /// Inserts an entire [`FyreSubtreeNode`] tree strictly iteratively (zero Rust stack recursion).
    fn ingest_subtree_iterative(
        &mut self,
        root: &FyreSubtreeNode,
        root_parent: Option<FyreNodeId>,
    ) -> Result<(), FyreDiagnostic> {
        let mut stack: Vec<(&FyreSubtreeNode, Option<FyreNodeId>)> = vec![(root, root_parent)];
        let mut seen_in_batch = HashSet::new();

        while let Some((sub, parent)) = stack.pop() {
            if self.nodes.len() >= MAX_STORE_NODES {
                return Err(
                    FyreDiagnostic::error(
                        diag_codes::BRIDGE_PROTOCOL,
                        format!("Store node budget exceeded ({MAX_STORE_NODES})"),
                    )
                    .with_node(sub.id),
                );
            }
            if !seen_in_batch.insert(sub.id) || self.nodes.contains_key(&sub.id) {
                return Err(
                    FyreDiagnostic::error(
                        diag_codes::BRIDGE_PROTOCOL,
                        format!("Duplicate node id {} in subtree commit", sub.id.0),
                    )
                    .with_node(sub.id),
                );
            }

            let mut node = FyreNode::new(sub.id, sub.kind, sub.tag.clone());
            node.parent = parent;
            node.children = sub.children.iter().map(|c| c.id).collect();
            node.attributes = sub.attributes.clone();
            node.text = sub.text.clone();
            node.inline_style = sub
                .inline_style
                .clone()
                .or_else(|| sub.attributes.get("style").cloned());
            node.resolved_styles = sub.resolved_styles.clone();
            node.control_state = sub.control_state.clone();
            node.interaction_states = sub.interaction_states;
            if let Some(FyreControlState::Text { ref value, .. }) = sub.control_state {
                node.text_draft = Some(FyreTextDraftState::from_committed(value));
            } else if let Some(val) = sub.attributes.get("value") {
                node.text_draft = Some(FyreTextDraftState::from_committed(val));
            }

            self.nodes.insert(sub.id, node);
            for child in sub.children.iter().rev() {
                stack.push((child, Some(sub.id)));
            }
        }
        Ok(())
    }

    fn remove_subtree_iterative(&mut self, id: FyreNodeId) {
        if let Some(parent_id) = self.nodes.get(&id).and_then(|n| n.parent)
            && let Some(parent) = self.nodes.get_mut(&parent_id)
        {
            parent.children.retain(|&c| c != id);
        }
        if self.root_id == Some(id) {
            self.root_id = None;
        }
        let mut stack = vec![id];
        while let Some(curr) = stack.pop() {
            if self.focused_node == Some(curr) {
                self.focused_node = None;
            }
            if let Some(node) = self.nodes.remove(&curr) {
                stack.extend(node.children);
            }
        }
    }
}
