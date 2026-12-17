//! Sanitized VML attribute parsing (`SafeAttributes` -> `FYRE-ATTR-001`) and complete
//! 14-attribute WAI-ARIA semantic tree extraction (`role` + 13 `aria-*`) wired directly onto
//! `rune::El` accessibility methods (`SPEC.md` §5.5, §9.1).

use std::collections::BTreeMap;

use fyre_bridge::{FyreDiagnostic, FyreNodeId, diag_codes};
use rune::{El, LiveRegion};

/// Canonical set of all 14 standard WAI-ARIA attributes (`SPEC.md` §9.1).
pub const STANDARD_ARIA_ATTRIBUTES: &[&str] = &[
    "role",
    "aria-label",
    "aria-description",
    "aria-labelledby",
    "aria-describedby",
    "aria-hidden",
    "aria-level",
    "aria-disabled",
    "aria-selected",
    "aria-checked",
    "aria-expanded",
    "aria-live",
    "aria-valuenow",
    "aria-valuemin",
    "aria-valuemax",
    "aria-valuetext",
];

/// Tri-state `aria-checked` value (`true`, `false`, or `mixed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AriaChecked {
    True,
    False,
    Mixed,
}

/// `aria-live` politeness setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AriaLive {
    Off,
    Polite,
    Assertive,
}

impl AriaLive {
    #[must_use]
    pub const fn to_rune(self) -> LiveRegion {
        match self {
            Self::Off => LiveRegion::Off,
            Self::Polite => LiveRegion::Polite,
            Self::Assertive => LiveRegion::Assertive,
        }
    }
}

/// Structured accessibility metadata extracted for a single VML node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FyreAccessibilityNode {
    pub node_id: FyreNodeId,
    pub tag: String,
    pub role: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub labelled_by: Option<String>,
    pub described_by: Option<String>,
    pub hidden: bool,
    pub level: Option<u32>,
    pub disabled: Option<bool>,
    pub selected: Option<bool>,
    pub checked: Option<AriaChecked>,
    pub expanded: Option<bool>,
    pub live: Option<AriaLive>,
    pub value_now: Option<f64>,
    pub value_min: Option<f64>,
    pub value_max: Option<f64>,
    pub value_text: Option<String>,
}

/// Snapshot of the accessibility tree produced during a render pass.
#[derive(Debug, Clone, Default)]
pub struct FyreAccessibilityTree {
    pub nodes: BTreeMap<FyreNodeId, FyreAccessibilityNode>,
    pub live_announcements: Vec<(String, AriaLive)>,
}

impl FyreAccessibilityTree {
    pub fn record(&mut self, node: FyreAccessibilityNode) {
        self.nodes.insert(node.node_id, node);
    }

    #[must_use]
    pub fn get(&self, id: FyreNodeId) -> Option<&FyreAccessibilityNode> {
        self.nodes.get(&id)
    }
}

/// Safe, non-panicking attribute extractor emitting `FYRE-ATTR-001` on malformed values.
pub struct SafeAttributes<'a> {
    node_id: FyreNodeId,
    attrs: &'a BTreeMap<String, String>,
    diagnostics: &'a mut Vec<FyreDiagnostic>,
}

impl<'a> SafeAttributes<'a> {
    #[must_use]
    pub fn new(
        node_id: FyreNodeId,
        attrs: &'a BTreeMap<String, String>,
        diagnostics: &'a mut Vec<FyreDiagnostic>,
    ) -> Self {
        Self { node_id, attrs, diagnostics }
    }

    #[must_use]
    pub fn str(&self, key: &str) -> Option<&'a str> {
        self.attrs.get(key).map(String::as_str)
    }

    #[must_use]
    pub fn bool_or(&mut self, key: &str, default: bool) -> bool {
        let Some(raw) = self.attrs.get(key) else {
            return default;
        };
        let t = raw.trim().to_ascii_lowercase();
        match t.as_str() {
            "true" | "1" | "yes" | "" => true,
            "false" | "0" | "no" => false,
            _ => {
                self.diagnostics.push(
                    FyreDiagnostic::warning(
                        diag_codes::ATTR_SANITIZED,
                        format!("Invalid boolean attribute {key}='{raw}'; using {default}"),
                    )
                    .with_node(self.node_id),
                );
                default
            }
        }
    }

    #[must_use]
    pub fn f64_clamped(&mut self, key: &str, min: f64, max: f64, default: f64) -> f64 {
        let Some(raw) = self.attrs.get(key) else {
            return default;
        };
        let trimmed = raw.trim().trim_end_matches("px");
        match trimmed.parse::<f64>() {
            Ok(v) if v.is_finite() => {
                if v < min || v > max {
                    self.diagnostics.push(
                        FyreDiagnostic::warning(
                            diag_codes::ATTR_SANITIZED,
                            format!(
                                "Out-of-range attribute {key}='{raw}' (expected {min}..={max}); clamped"
                            ),
                        )
                        .with_node(self.node_id),
                    );
                }
                v.clamp(min, max)
            }
            _ => {
                self.diagnostics.push(
                    FyreDiagnostic::warning(
                        diag_codes::ATTR_SANITIZED,
                        format!("Non-finite or invalid numeric attribute {key}='{raw}'; using {default}"),
                    )
                    .with_node(self.node_id),
                );
                default
            }
        }
    }

    #[must_use]
    pub fn f32_opt(&mut self, key: &str, min: f32, max: f32) -> Option<f32> {
        let raw = self.attrs.get(key)?;
        let trimmed = raw.trim().trim_end_matches("px");
        match trimmed.parse::<f32>() {
            Ok(v) if v.is_finite() => {
                if v < min || v > max {
                    self.diagnostics.push(
                        FyreDiagnostic::warning(
                            diag_codes::ATTR_SANITIZED,
                            format!(
                                "Out-of-range attribute {key}='{raw}' (expected {min}..={max}); clamped"
                            ),
                        )
                        .with_node(self.node_id),
                    );
                }
                Some(v.clamp(min, max))
            }
            _ => {
                self.diagnostics.push(
                    FyreDiagnostic::warning(
                        diag_codes::ATTR_SANITIZED,
                        format!("Invalid numeric attribute {key}='{raw}'; ignored"),
                    )
                    .with_node(self.node_id),
                );
                None
            }
        }
    }

    #[must_use]
    pub fn u32_clamped(&mut self, key: &str, min: u32, max: u32, default: u32) -> u32 {
        let Some(raw) = self.attrs.get(key) else {
            return default;
        };
        match raw.trim().parse::<u32>() {
            Ok(v) => {
                if v < min || v > max {
                    self.diagnostics.push(
                        FyreDiagnostic::warning(
                            diag_codes::ATTR_SANITIZED,
                            format!(
                                "Out-of-range integer attribute {key}='{raw}' (expected {min}..={max}); clamped"
                            ),
                        )
                        .with_node(self.node_id),
                    );
                }
                v.clamp(min, max)
            }
            Err(_) => {
                self.diagnostics.push(
                    FyreDiagnostic::warning(
                        diag_codes::ATTR_SANITIZED,
                        format!("Invalid integer attribute {key}='{raw}'; using {default}"),
                    )
                    .with_node(self.node_id),
                );
                default
            }
        }
    }

    /// Extracts all 14 WAI-ARIA attributes (`role` + 13 `aria-*`) cleanly into a
    /// [`FyreAccessibilityNode`].
    #[must_use]
    pub fn extract_aria(
        &mut self,
        tag: &str,
        modifier_label: Option<&str>,
        modifier_hint: Option<&str>,
        modifier_role: Option<&str>,
    ) -> FyreAccessibilityNode {
        let role = self
            .str("role")
            .or(modifier_role)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let label = self
            .str("aria-label")
            .or(modifier_label)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let description = self
            .str("aria-description")
            .or(modifier_hint)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let labelled_by = self
            .str("aria-labelledby")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let described_by = self
            .str("aria-describedby")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let hidden = self.attrs.contains_key("aria-hidden") && self.bool_or("aria-hidden", false);
        let level = self
            .attrs
            .contains_key("aria-level")
            .then(|| self.u32_clamped("aria-level", 1, 6, 1));
        let disabled = self
            .attrs
            .contains_key("aria-disabled")
            .then(|| self.bool_or("aria-disabled", false))
            .or_else(|| {
                self.attrs
                    .contains_key("disabled")
                    .then(|| self.bool_or("disabled", true))
            });
        let selected = self
            .attrs
            .contains_key("aria-selected")
            .then(|| self.bool_or("aria-selected", false));
        let checked = self.str("aria-checked").and_then(|raw| {
            match raw.trim().to_ascii_lowercase().as_str() {
                "true" => Some(AriaChecked::True),
                "false" => Some(AriaChecked::False),
                "mixed" => Some(AriaChecked::Mixed),
                _ => {
                    self.diagnostics.push(
                        FyreDiagnostic::warning(
                            diag_codes::ATTR_SANITIZED,
                            format!("Invalid aria-checked='{raw}'"),
                        )
                        .with_node(self.node_id),
                    );
                    None
                }
            }
        });
        let expanded = self
            .attrs
            .contains_key("aria-expanded")
            .then(|| self.bool_or("aria-expanded", false));
        let live = self.str("aria-live").and_then(|raw| {
            match raw.trim().to_ascii_lowercase().as_str() {
                "off" => Some(AriaLive::Off),
                "polite" => Some(AriaLive::Polite),
                "assertive" => Some(AriaLive::Assertive),
                _ => {
                    self.diagnostics.push(
                        FyreDiagnostic::warning(
                            diag_codes::ATTR_SANITIZED,
                            format!("Invalid aria-live='{raw}'"),
                        )
                        .with_node(self.node_id),
                    );
                    None
                }
            }
        });
        let value_now = self
            .attrs
            .contains_key("aria-valuenow")
            .then(|| self.f64_clamped("aria-valuenow", -1.0e9, 1.0e9, 0.0));
        let value_min = self
            .attrs
            .contains_key("aria-valuemin")
            .then(|| self.f64_clamped("aria-valuemin", -1.0e9, 1.0e9, 0.0));
        let value_max = self
            .attrs
            .contains_key("aria-valuemax")
            .then(|| self.f64_clamped("aria-valuemax", -1.0e9, 1.0e9, 100.0));
        let value_text = self
            .str("aria-valuetext")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        FyreAccessibilityNode {
            node_id: self.node_id,
            tag: tag.to_owned(),
            role,
            label,
            description,
            labelled_by,
            described_by,
            hidden,
            level,
            disabled,
            selected,
            checked,
            expanded,
            live,
            value_now,
            value_min,
            value_max,
            value_text,
        }
    }
}

/// Maps a known WAI-ARIA role string to a static `&'static str` recognized by `rune::El::role`.
#[must_use]
pub fn static_aria_role(role: &str) -> Option<&'static str> {
    match role.trim().to_ascii_lowercase().as_str() {
        "button" => Some("button"),
        "checkbox" => Some("checkbox"),
        "switch" => Some("switch"),
        "radio" => Some("radio"),
        "radiogroup" => Some("radiogroup"),
        "textbox" => Some("textbox"),
        "searchbox" => Some("searchbox"),
        "slider" => Some("slider"),
        "spinbutton" => Some("spinbutton"),
        "combobox" => Some("combobox"),
        "listbox" => Some("listbox"),
        "option" => Some("option"),
        "link" => Some("link"),
        "heading" => Some("heading"),
        "img" | "image" => Some("img"),
        "progressbar" => Some("progressbar"),
        "meter" => Some("meter"),
        "status" => Some("status"),
        "alert" => Some("alert"),
        "alertdialog" => Some("alertdialog"),
        "dialog" => Some("dialog"),
        "region" => Some("region"),
        "navigation" => Some("navigation"),
        "main" => Some("main"),
        "banner" => Some("banner"),
        "complementary" => Some("complementary"),
        "contentinfo" => Some("contentinfo"),
        "list" => Some("list"),
        "listitem" => Some("listitem"),
        "table" => Some("table"),
        "row" => Some("row"),
        "cell" => Some("cell"),
        "columnheader" => Some("columnheader"),
        "tablist" => Some("tablist"),
        "tab" => Some("tab"),
        "tabpanel" => Some("tabpanel"),
        "menu" => Some("menu"),
        "menuitem" => Some("menuitem"),
        "toolbar" => Some("toolbar"),
        "tooltip" => Some("tooltip"),
        "separator" => Some("separator"),
        "group" => Some("group"),
        "form" => Some("form"),
        _ => None,
    }
}

/// Wires ALL 14 standard WAI-ARIA attributes from [`FyreAccessibilityNode`] directly onto a
/// concrete [`rune::El`] so `Runtime::accessibility_tree()` exposes full native semantics.
#[must_use]
pub fn apply_aria_to_el(mut el: El, a11y: &FyreAccessibilityNode) -> El {
    if let Some(ref role) = a11y.role
        && let Some(static_role) = static_aria_role(role)
    {
        el = el.role(static_role);
    }
    if let Some(ref label) = a11y.label {
        el = el.label(label.clone());
    }
    if let Some(ref desc) = a11y.description {
        el = el.description(desc.clone());
    }
    if let Some(ref labelled_by) = a11y.labelled_by {
        el = el.labelled_by(labelled_by.clone());
    }
    if let Some(ref described_by) = a11y.described_by {
        el = el.described_by(described_by.clone());
    }
    if a11y.hidden {
        el = el.a11y_hidden();
    }
    if let Some(level) = a11y.level {
        el = el.level(level);
    }
    if let Some(disabled) = a11y.disabled {
        el = el.aria_disabled(disabled);
    }
    match a11y.checked {
        Some(AriaChecked::True) => el = el.checked(true),
        Some(AriaChecked::False) => el = el.checked(false),
        Some(AriaChecked::Mixed) => el = el.checked_mixed(),
        None => {
            // Rune encodes `aria-selected` on `tab`/`option` roles through `El::checked(bool)`.
            if let Some(selected) = a11y.selected {
                el = el.checked(selected);
            }
        }
    }
    if let Some(expanded) = a11y.expanded {
        el = el.expanded(expanded);
    }
    if let Some(live) = a11y.live {
        el = el.live_region(live.to_rune());
    }
    if let Some(now) = a11y.value_now {
        let min = a11y.value_min.unwrap_or(0.0);
        let max = a11y.value_max.unwrap_or(100.0);
        el = el.range_value(now, min, max);
    }
    if let Some(ref vt) = a11y.value_text {
        el = el.a11y_value(vt.clone());
    }
    el
}
