//! Boot-frozen [`FyreElementRegistry`], exact 9-tag reserved lowercase envelope enforcement
//! (`FYRE-TAG-004`), O(1) typo hints (`FYRE-TAG-002`), unknown tag fallback (`FYRE-TAG-001`),
//! custom view fault isolation (`FYRE-VIEW-001`), and truthful [`FyreDialectManifest`] generation
//! (`SPEC.md` §3, §5).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use fyre_bridge::{
    FyreControlStateSchema, FyreDiagnostic, FyreDialectCapabilities, FyreDialectManifest,
    FyreElementDefinitionSpec, FyreNodeId, diag_codes,
};
use rune::El;

use crate::modifiers::{RuneResolvedStyle, builtin_modifier_names, supports_probe_statement};

/// Canonical normalized dialect name for this client (`SPEC.md` §3.1).
pub const FYRE_DIALECT: &str = "rune";
/// Canonical VML media type (`SPEC.md` §3.1).
pub const VML_MEDIA_TYPE: &str = "text/rune+vml";
/// Canonical VSS dialect media type (`SPEC.md` §3.1).
pub const VSS_MEDIA_TYPE: &str = "text/rune+vss";

/// Exact 9 lowercase reserved HTML/VML envelope tags forbidden from custom registration
/// (`SPEC.md` §3.3 -> `FYRE-TAG-004`). PascalCase tags (`<Link>`, `<Title>`, `<Template>`)
/// are explicitly permitted!
pub const RESERVED_ENVELOPE_TAGS: &[&str] = &[
    "vml", "head", "body", "title", "meta", "link", "script", "style", "template",
];

/// Complete catalog of 81 built-in Rune VML elements. Every single element listed here is
/// genuinely rendered by [`crate::renderer`] (1:1 Manifest Truth Rule).
pub const RUNE_BUILTIN_ELEMENTS: &[(&str, &[&str], FyreControlStateSchema, &str)] = &[
    // Layout (15)
    ("VStack", &["spacing", "alignment", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("HStack", &["spacing", "alignment", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("ZStack", &["alignment", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("ScrollView", &["axes", "id", "class", "style"], FyreControlStateSchema::None, "region"),
    ("Grid", &["columns", "spacing", "id", "class", "style"], FyreControlStateSchema::None, "grid"),
    ("Spacer", &["minLength", "id", "class", "style"], FyreControlStateSchema::None, "presentation"),
    ("Divider", &["orientation", "id", "class", "style"], FyreControlStateSchema::None, "separator"),
    ("Section", &["title", "id", "class", "style"], FyreControlStateSchema::None, "region"),
    ("Group", &["id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("GroupBox", &["title", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("Card", &["title", "id", "class", "style"], FyreControlStateSchema::None, "region"),
    ("Box", &["id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("SplitView", &["axis", "ratio", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("Overlay", &["alignment", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("SafeArea", &["edges", "id", "class", "style"], FyreControlStateSchema::None, "region"),
    // Collections (6)
    ("List", &["rowHeight", "id", "class", "style"], FyreControlStateSchema::None, "list"),
    ("LazyVStack", &["rowHeight", "spacing", "id", "class", "style"], FyreControlStateSchema::None, "list"),
    ("Table", &["id", "class", "style"], FyreControlStateSchema::None, "table"),
    ("TableColumn", &["title", "width", "id", "class", "style"], FyreControlStateSchema::None, "columnheader"),
    ("TableRow", &["id", "class", "style"], FyreControlStateSchema::None, "row"),
    ("ForEach", &["id", "class", "style"], FyreControlStateSchema::None, "group"),
    // Text & Markdown (8)
    ("Text", &["context", "id", "class", "style"], FyreControlStateSchema::None, "text"),
    ("Heading", &["level", "id", "class", "style"], FyreControlStateSchema::None, "heading"),
    ("Label", &["icon", "systemImage", "id", "class", "style"], FyreControlStateSchema::None, "text"),
    ("Badge", &["variant", "id", "class", "style"], FyreControlStateSchema::None, "status"),
    ("Code", &["language", "id", "class", "style"], FyreControlStateSchema::None, "code"),
    ("Markdown", &["source", "id", "class", "style"], FyreControlStateSchema::None, "article"),
    ("Link", &["href", "destination", "id", "class", "style"], FyreControlStateSchema::None, "link"),
    ("Title", &["id", "class", "style"], FyreControlStateSchema::None, "heading"),
    // Form Controls (17)
    ("Button", &["variant", "disabled", "action", "id", "class", "style"], FyreControlStateSchema::None, "button"),
    ("TextField", &["value", "placeholder", "disabled", "id", "class", "style"], FyreControlStateSchema::Text, "textbox"),
    ("SecureField", &["value", "placeholder", "disabled", "id", "class", "style"], FyreControlStateSchema::Text, "textbox"),
    ("TextEditor", &["value", "placeholder", "disabled", "id", "class", "style"], FyreControlStateSchema::Text, "textbox"),
    ("Toggle", &["checked", "disabled", "id", "class", "style"], FyreControlStateSchema::Checked, "switch"),
    ("Checkbox", &["checked", "disabled", "id", "class", "style"], FyreControlStateSchema::Checked, "checkbox"),
    ("Switch", &["checked", "disabled", "id", "class", "style"], FyreControlStateSchema::Checked, "switch"),
    ("Radio", &["checked", "name", "value", "disabled", "id", "class", "style"], FyreControlStateSchema::Checked, "radio"),
    ("Slider", &["value", "min", "max", "step", "disabled", "id", "class", "style"], FyreControlStateSchema::Numeric, "slider"),
    ("Stepper", &["value", "min", "max", "step", "disabled", "id", "class", "style"], FyreControlStateSchema::Numeric, "spinbutton"),
    ("Picker", &["value", "options", "disabled", "id", "class", "style"], FyreControlStateSchema::Selection, "combobox"),
    ("SegmentedControl", &["value", "options", "disabled", "id", "class", "style"], FyreControlStateSchema::Selection, "tablist"),
    ("DatePicker", &["value", "min", "max", "disabled", "id", "class", "style"], FyreControlStateSchema::Date, "textbox"),
    ("ColorPicker", &["value", "disabled", "id", "class", "style"], FyreControlStateSchema::Color, "button"),
    ("SearchBar", &["value", "placeholder", "disabled", "id", "class", "style"], FyreControlStateSchema::Text, "searchbox"),
    ("Form", &["id", "class", "style"], FyreControlStateSchema::None, "form"),
    ("Field", &["label", "hint", "error", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    // Indicators & Graphics (17)
    ("ProgressView", &["value", "max", "label", "id", "class", "style"], FyreControlStateSchema::Numeric, "progressbar"),
    ("Gauge", &["value", "min", "max", "label", "id", "class", "style"], FyreControlStateSchema::Numeric, "meter"),
    ("Spinner", &["label", "id", "class", "style"], FyreControlStateSchema::None, "status"),
    ("Chart", &["kind", "data", "color", "width", "height", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Canvas", &["kind", "width", "height", "stroke", "strokeWidth", "data", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Rectangle", &["width", "height", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("RoundedRectangle", &["width", "height", "cornerRadius", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Circle", &["width", "height", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Capsule", &["width", "height", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Ellipse", &["width", "height", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Path", &["d", "width", "height", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Image", &["src", "width", "height", "alt", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("AsyncImage", &["src", "phase", "width", "height", "alt", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Svg", &["src", "width", "height", "alt", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Symbol", &["name", "size", "color", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("Icon", &["name", "size", "color", "id", "class", "style"], FyreControlStateSchema::None, "img"),
    ("ContentUnavailableView", &["title", "description", "systemImage", "id", "class", "style"], FyreControlStateSchema::None, "status"),
    // Navigation & Overlays (15)
    ("NavigationStack", &["title", "id", "class", "style"], FyreControlStateSchema::None, "navigation"),
    ("NavigationLink", &["destination", "href", "id", "class", "style"], FyreControlStateSchema::None, "link"),
    ("TabView", &["selected", "value", "id", "class", "style"], FyreControlStateSchema::Selection, "tablist"),
    ("Tab", &["value", "title", "id", "class", "style"], FyreControlStateSchema::None, "tab"),
    ("Toolbar", &["id", "class", "style"], FyreControlStateSchema::None, "toolbar"),
    ("Menu", &["title", "open", "id", "class", "style"], FyreControlStateSchema::None, "menu"),
    ("Sheet", &["isPresented", "title", "id", "class", "style"], FyreControlStateSchema::None, "dialog"),
    ("FullScreenCover", &["isPresented", "title", "id", "class", "style"], FyreControlStateSchema::None, "dialog"),
    ("Popover", &["isPresented", "title", "id", "class", "style"], FyreControlStateSchema::None, "dialog"),
    ("Alert", &["title", "message", "variant", "id", "class", "style"], FyreControlStateSchema::None, "alert"),
    ("Dialog", &["title", "message", "open", "id", "class", "style"], FyreControlStateSchema::None, "dialog"),
    ("Toast", &["message", "variant", "id", "class", "style"], FyreControlStateSchema::None, "status"),
    ("Tooltip", &["content", "id", "class", "style"], FyreControlStateSchema::None, "tooltip"),
    ("DisclosureGroup", &["title", "expanded", "isExpanded", "id", "class", "style"], FyreControlStateSchema::Checked, "group"),
    ("Template", &["name", "presentation", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    // Animations (3)
    ("AnimatedBox", &["duration", "spring", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("PhaseAnimator", &["phase", "id", "class", "style"], FyreControlStateSchema::None, "group"),
    ("KeyframeAnimator", &["progress", "id", "class", "style"], FyreControlStateSchema::None, "group"),
];

/// Context passed into a registered custom Rune view builder (`SPEC.md` §5.6).
pub struct CustomViewContext<'a> {
    pub node_id: FyreNodeId,
    pub tag: &'a str,
    pub attributes: &'a BTreeMap<String, String>,
    pub text: &'a str,
    pub style: &'a RuneResolvedStyle,
    pub children: Vec<El>,
}

/// Custom view renderer returning `Result<El, String>` for fault isolation (`FYRE-VIEW-001`).
pub type CustomViewRenderer = Arc<dyn Fn(CustomViewContext<'_>) -> Result<El, String> + Send + Sync>;

/// Native function handler invoked via `fyre.invokeFunction(...)` (`SPEC.md` §3.5).
pub type NativeFunctionHandler = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// Lookup outcome when resolving a VML element tag during rendering.
pub enum TagLookupResult<'a> {
    BuiltIn(&'static str),
    Custom(&'a CustomViewRenderer),
    Unknown { typo_suggestion: Option<String> },
}

/// Boot-frozen registry of built-in elements, custom views, and native functions (`SPEC.md` §3.2).
pub struct FyreElementRegistry {
    builtins: HashMap<&'static str, (&'static [&'static str], FyreControlStateSchema, &'static str)>,
    lowercase_index: HashMap<String, String>,
    custom_views: HashMap<String, (Vec<String>, CustomViewRenderer)>,
    native_functions: HashMap<String, NativeFunctionHandler>,
    frozen: bool,
}

impl Default for FyreElementRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FyreElementRegistry {
    #[must_use]
    pub fn new() -> Self {
        let mut builtins = HashMap::with_capacity(RUNE_BUILTIN_ELEMENTS.len());
        let mut lowercase_index = HashMap::with_capacity(RUNE_BUILTIN_ELEMENTS.len());
        for &(tag, attrs, schema, role) in RUNE_BUILTIN_ELEMENTS {
            builtins.insert(tag, (attrs, schema, role));
            lowercase_index.insert(tag.to_ascii_lowercase(), tag.to_owned());
        }
        Self {
            builtins,
            lowercase_index,
            custom_views: HashMap::new(),
            native_functions: HashMap::new(),
            frozen: false,
        }
    }

    #[must_use]
    pub const fn is_frozen(&self) -> bool {
        self.frozen
    }

    /// Freezes element, modifier, and native function registries at `engine.start()` (`SPEC.md` §3.2).
    pub fn freeze(&mut self) {
        self.frozen = true;
    }

    /// Registers a custom Rune view tag before `engine.start()`.
    /// Rejects the exact 9 lowercase reserved envelope tags with `FYRE-TAG-004` while accepting
    /// PascalCase `<Link>`, `<Title>`, `<Template>`.
    pub fn register_custom_view(
        &mut self,
        tag: impl Into<String>,
        observed_attributes: Option<Vec<String>>,
        renderer: CustomViewRenderer,
    ) -> Result<(), FyreDiagnostic> {
        let tag = tag.into();
        if self.frozen {
            return Err(FyreDiagnostic::error(
                diag_codes::TAG_RESERVED,
                format!("Cannot register custom view <{tag}> after engine.start() freeze"),
            ));
        }
        if is_reserved_envelope_tag(&tag) {
            return Err(FyreDiagnostic::error(
                diag_codes::TAG_RESERVED,
                format!("Tag <{tag}> is a reserved lowercase VML envelope tag (FYRE-TAG-004)"),
            ));
        }
        if tag.trim().is_empty() {
            return Err(FyreDiagnostic::error(
                diag_codes::TAG_RESERVED,
                "Custom view tag name cannot be empty",
            ));
        }
        let attrs = observed_attributes.unwrap_or_default();
        self.lowercase_index
            .insert(tag.to_ascii_lowercase(), tag.clone());
        self.custom_views.insert(tag, (attrs, renderer));
        Ok(())
    }

    /// Registers a host native function before `engine.start()`.
    pub fn register_native_function(
        &mut self,
        name: impl Into<String>,
        handler: NativeFunctionHandler,
    ) -> Result<(), FyreDiagnostic> {
        let name = name.into();
        if self.frozen {
            return Err(FyreDiagnostic::error(
                diag_codes::TAG_RESERVED,
                format!("Cannot register native function '{name}' after engine.start() freeze"),
            ));
        }
        self.native_functions.insert(name, handler);
        Ok(())
    }

    pub fn invoke_native_function(&self, name: &str, payload_json: &str) -> Result<String, String> {
        let handler = self
            .native_functions
            .get(name)
            .ok_or_else(|| format!("Unknown native function '{name}'"))?;
        handler(payload_json)
    }

    /// Looks up a tag with O(1) case-insensitive typo hint resolution (`FYRE-TAG-002`).
    #[must_use]
    pub fn lookup(&self, tag: &str) -> TagLookupResult<'_> {
        if let Some((_, renderer)) = self.custom_views.get(tag) {
            return TagLookupResult::Custom(renderer);
        }
        if let Some((&canonical, _)) = self.builtins.get_key_value(tag) {
            return TagLookupResult::BuiltIn(canonical);
        }
        let typo_suggestion = self.lowercase_index.get(&tag.to_ascii_lowercase()).cloned();
        TagLookupResult::Unknown { typo_suggestion }
    }

    /// Builds a truthful [`FyreDialectManifest`] reflecting ONLY genuinely implemented elements,
    /// observed attributes, modifiers, native functions, and dynamically observable capabilities
    /// (`SPEC.md` §3.1, §3.5).
    #[must_use]
    pub fn build_manifest(
        &self,
        custom_modifiers: &[String],
        capabilities: &[String],
    ) -> FyreDialectManifest {
        let mut elements: Vec<FyreElementDefinitionSpec> =
            Vec::with_capacity(RUNE_BUILTIN_ELEMENTS.len() + self.custom_views.len());
        for &(tag, attrs, schema, role) in RUNE_BUILTIN_ELEMENTS {
            if self.custom_views.contains_key(tag) {
                continue;
            }
            let context_specific = matches!(
                tag,
                "Image"
                    | "AsyncImage"
                    | "Canvas"
                    | "Rectangle"
                    | "RoundedRectangle"
                    | "Circle"
                    | "Capsule"
                    | "Ellipse"
                    | "Path"
                    | "Svg"
            );
            let template_slots = if tag == "AsyncImage" {
                vec![
                    "phase.empty".to_owned(),
                    "phase.success".to_owned(),
                    "phase.failure".to_owned(),
                ]
            } else {
                Vec::new()
            };
            elements.push(FyreElementDefinitionSpec {
                tag_name: tag.to_owned(),
                observed_attributes: attrs.iter().copied().map(str::to_owned).collect(),
                form_associated: schema != FyreControlStateSchema::None,
                control_state_schema: schema,
                default_aria_role: role.to_owned(),
                template_slots,
                context_specific_modifiers: context_specific,
                js_properties: Vec::new(),
                js_methods: Vec::new(),
                dispatched_events: match schema {
                    FyreControlStateSchema::Text => vec!["input".to_owned(), "change".to_owned()],
                    FyreControlStateSchema::None => {
                        if matches!(tag, "Button" | "Link" | "NavigationLink") {
                            vec!["press".to_owned()]
                        } else if matches!(tag, "Sheet" | "FullScreenCover") {
                            vec!["dismiss".to_owned()]
                        } else {
                            Vec::new()
                        }
                    }
                    _ => vec!["change".to_owned()],
                },
            });
        }

        let mut custom_tags: Vec<(&String, &Vec<String>)> = self
            .custom_views
            .iter()
            .map(|(k, (attrs, _))| (k, attrs))
            .collect();
        custom_tags.sort_by(|a, b| a.0.cmp(b.0));
        for (tag, attrs) in custom_tags {
            elements.push(FyreElementDefinitionSpec {
                tag_name: tag.clone(),
                observed_attributes: attrs.clone(),
                form_associated: false,
                control_state_schema: FyreControlStateSchema::None,
                default_aria_role: "group".to_owned(),
                template_slots: Vec::new(),
                context_specific_modifiers: false,
                js_properties: Vec::new(),
                js_methods: Vec::new(),
                dispatched_events: Vec::new(),
            });
        }

        let mut modifiers = builtin_modifier_names();
        for cm in custom_modifiers {
            if !modifiers.iter().any(|m| m == cm) {
                modifiers.push(cm.clone());
            }
        }
        modifiers.sort();

        let mut native_functions: Vec<String> = self.native_functions.keys().cloned().collect();
        native_functions.sort();

        let mut caps = capabilities.to_vec();
        caps.sort();

        FyreDialectManifest {
            dialect: FYRE_DIALECT.to_owned(),
            content_type: VML_MEDIA_TYPE.to_owned(),
            vss_media_type: VSS_MEDIA_TYPE.to_owned(),
            elements,
            modifiers,
            native_functions,
            capability_ids: caps,
        }
    }

    /// Constructs [`FyreDialectCapabilities`] wired with a lock-free `@supports` signature probe.
    #[must_use]
    pub fn build_dialect_capabilities(&self, custom_modifiers: Vec<String>) -> FyreDialectCapabilities {
        let mut elements: Vec<String> = RUNE_BUILTIN_ELEMENTS
            .iter()
            .map(|&(tag, _, _, _)| tag.to_owned())
            .collect();
        elements.extend(self.custom_views.keys().cloned());

        let mut modifiers = builtin_modifier_names();
        modifiers.extend(custom_modifiers.iter().cloned());

        FyreDialectCapabilities::new(FYRE_DIALECT, elements, modifiers)
            .with_signature_probe(move |stmt: &str| supports_probe_statement(stmt, &custom_modifiers))
    }
}

/// Returns `true` ONLY for the exact 9 lowercase reserved envelope tags (`SPEC.md` §3.3).
/// PascalCase `<Link>`, `<Title>`, `<Template>` return `false`.
#[must_use]
pub fn is_reserved_envelope_tag(tag: &str) -> bool {
    RESERVED_ENVELOPE_TAGS.contains(&tag)
}
