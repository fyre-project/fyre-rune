//! Fyre Layer-2 native Rune GPU UI runtime (`text/rune+vml` · `text/rune+vss` · `text/vss`).
//!
//! Renders VML 2.1.0 documents, atomic `RenderCommit` diffs, and VSS 1.1.0 stylesheets into
//! GPU-accelerated Rune `El` trees with strict unidirectional data flow (`SPEC.md` v1.2.0).

use fyre_bridge::{FyreClientProfile, FyreGpuBackend, FyreInputModality, FyreTarget};

pub mod capabilities;
#[cfg(all(debug_assertions, not(doctest)))]
pub mod devtools;
pub mod engine;
pub mod media;
pub mod modifiers;
pub mod navigation;
pub mod registry;
pub mod renderer;
pub mod safe_attributes;
pub mod store;

/// Canonical Fyre dialect identifier for Rune (`SPEC.md` §1.2).
pub const FYRE_DIALECT: &str = "rune";
/// Canonical VML 2.1.0 media type for the Rune dialect (`SPEC.md` §1.2).
pub const VML_MEDIA_TYPE: &str = "text/rune+vml";
/// Legacy VML media type accepted during content negotiation (`SPEC.md` §1.2).
pub const VML_LEGACY_MEDIA_TYPE: &str = "text/vml+rune";
/// Canonical dialect-specific VSS 1.1.0 media type for Rune (`SPEC.md` §1.2).
pub const VSS_MEDIA_TYPE: &str = "text/rune+vss";
/// Legacy VSS media type accepted during content negotiation (`SPEC.md` §1.2).
pub const VSS_LEGACY_MEDIA_TYPE: &str = "text/vss+rune";
/// Generic dialect-agnostic VSS 1.1.0 media type (`SPEC.md` §1.2).
pub const VSS_GENERIC_MEDIA_TYPE: &str = fyre_bridge::VSS_GENERIC_MEDIA_TYPE;

/// Constructs the default macOS Metal Rune [`FyreClientProfile`].
#[must_use]
pub fn rune_macos_profile() -> FyreClientProfile {
    let mut profile = FyreClientProfile::new(FYRE_DIALECT);
    profile.target = FyreTarget::Macos;
    profile.os = "macos".to_owned();
    profile.scale = 2.0;
    profile.gpu = Some(FyreGpuBackend::Metal);
    profile.refresh_rate = Some(120);
    profile
}

/// Constructs a Linux Vulkan Rune [`FyreClientProfile`].
#[must_use]
pub fn rune_linux_vulkan_profile() -> FyreClientProfile {
    let mut profile = FyreClientProfile::new(FYRE_DIALECT);
    profile.target = FyreTarget::Linux;
    profile.os = "linux".to_owned();
    profile.scale = 1.5;
    profile.gpu = Some(FyreGpuBackend::Vulkan);
    profile.refresh_rate = Some(144);
    profile
}

/// Constructs a Windows DirectX 12 Rune [`FyreClientProfile`].
#[must_use]
pub fn rune_windows_dx12_profile() -> FyreClientProfile {
    let mut profile = FyreClientProfile::new(FYRE_DIALECT);
    profile.target = FyreTarget::Windows;
    profile.os = "windows".to_owned();
    profile.scale = 1.25;
    profile.gpu = Some(FyreGpuBackend::Dx12);
    profile.refresh_rate = Some(60);
    profile
}

/// Constructs an iOS Metal Rune [`FyreClientProfile`].
#[must_use]
pub fn rune_ios_profile() -> FyreClientProfile {
    let mut profile = FyreClientProfile::new(FYRE_DIALECT);
    profile.target = FyreTarget::Ios;
    profile.os = "ios".to_owned();
    profile.input = FyreInputModality::Touch;
    profile.scale = 3.0;
    profile.width = 393;
    profile.height = 852;
    profile.gpu = Some(FyreGpuBackend::Metal);
    profile.refresh_rate = Some(120);
    profile
}

/// Constructs an Android Vulkan Rune [`FyreClientProfile`].
#[must_use]
pub fn rune_android_profile() -> FyreClientProfile {
    let mut profile = FyreClientProfile::new(FYRE_DIALECT);
    profile.target = FyreTarget::Android;
    profile.os = "android".to_owned();
    profile.input = FyreInputModality::Touch;
    profile.scale = 2.75;
    profile.width = 412;
    profile.height = 915;
    profile.gpu = Some(FyreGpuBackend::Vulkan);
    profile.refresh_rate = Some(120);
    profile
}

pub use capabilities::{
    ALLOWED_HAPTIC_STYLES, CAP_CLIPBOARD, CAP_FILE_PICKER, CAP_HAPTICS, CAP_SHARE,
    PickedFileRecord, RuneCapabilityBridge, RuneCapabilityEffect, RuneClipboardCapability,
    RuneFilePickerCapability, RuneHapticsCapability, RuneShareCapability,
    default_layer2_capabilities, map_haptic_style,
};
#[cfg(all(debug_assertions, not(doctest)))]
pub use devtools::{DevToolsServer, FyreDiagnosticsOverlay, FyreNodeHighlightOverlay};
pub use engine::{FyreEngine, FyreTabSession, PendingRuneSideEffects};
pub use media::{
    AsyncImagePhase, FontRegistrationOutcome, FyreAssetSource, FyreFontRegistry, FyreImageLoader,
    LoadedImage, MAX_CACHED_IMAGES, MAX_FONT_BYTES, MAX_IMAGE_DIMENSION, PendingFontRegistration,
    is_valid_font_magic,
};
pub use modifiers::{
    ClipShapeVal, CursorVal, CustomModifierEntry, CustomModifierHandler, FlexAlignVal,
    FlexJustifyVal, MAX_AST_NODES, MAX_EXPR_DEPTH, MAX_MODIFIERS_PER_NODE, MAX_PARSE_ISSUES,
    MAX_STYLE_BYTES, MODIFIER_LRU_CAPACITY, MaterialVal, ModifierArg, ModifierCall,
    ModifierContextKind, MotionVal, ObjectFitVal, ParsedModifierChain, RUNE_BUILTIN_MODIFIERS,
    RuneLength, RuneModifierParser, RuneResolvedStyle, ScrollModeVal, ShadowVal, TextAlignVal,
    builtin_modifier_context, builtin_modifier_names, is_builtin_modifier_name, parse_color_str,
    parse_typed_attr_value, resolve_rune_font_family, supports_probe_statement,
};
pub use navigation::{
    ActiveModalPresentation, FrozenSnapshotCache, FyreNavigationState, FyreReachabilityMonitor,
    FyreRestorableSessionState, FyreWindowCoordinator, HistoryEntry, MAX_FROZEN_SNAPSHOTS,
    MAX_HISTORY_ENTRIES, MAX_SESSION_STATE_BYTES, ModalPresentationKind, sanitize_deep_link,
};
pub use registry::{
    CustomViewContext, CustomViewRenderer, FyreElementRegistry, NativeFunctionHandler,
    RESERVED_ENVELOPE_TAGS, RUNE_BUILTIN_ELEMENTS, TagLookupResult, is_reserved_envelope_tag,
};
pub use renderer::{
    FyreRuneAppState, FyreRuneState, FyreUiAction, MAX_RUNE_RENDER_DEPTH, MAX_TABLE_COLUMNS,
    RenderCtx, RuneThemePalette, VirtualListCache, VirtualListStats, node_element_key,
    render_store_iterative, render_tab_tree, sync_geometry_from_runtime,
};
pub use safe_attributes::{
    AriaChecked, AriaLive, FyreAccessibilityNode, FyreAccessibilityTree, STANDARD_ARIA_ATTRIBUTES,
    SafeAttributes, apply_aria_to_el, static_aria_role,
};
pub use store::{
    FyreNode, FyreNodeStore, FyreTextDraftState, MAX_STORE_NODES, PendingScrollRequest,
    byte_offset_to_utf16, is_newer_revision, next_edit_revision, utf16_len, utf16_to_byte_offset,
};

pub use fyre_bridge;
