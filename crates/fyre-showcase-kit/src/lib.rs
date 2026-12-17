//! Layer-4 Fyre Rune 16-route interactive showcase kit (`SPEC.md` §12).

pub mod controller;
pub mod fixtures;
pub mod routes;
pub mod vss_fixtures;

pub use controller::{
    FYRE_MARK_SVG_BYTES, FYRE_PREVIEW_PNG_BYTES, HighlightSpan, HighlightTokenKind, InspectorTab,
    RouteCheckResult, ShowcaseController, ShowcaseVerificationReport, showcase_asset_source,
    tokenize_source_line,
};
pub use fixtures::ShowcaseState;
pub use routes::{SHOWCASE_ROUTES, ShowcaseRoute, find_route};
pub use vss_fixtures::{RUNE_VSS, TOKENS_VSS};
