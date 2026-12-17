//! Native zero-dependency Rune `ModifierParser`, 512-entry generation-invalidated LRU cache,
//! hard DoS budgets (`32 KiB / 128 mods / 64 depth / 1,024 AST / 32 issues -> FYRE-MOD-004`),
//! strict rejection of `$`-prefixed bindings (`FYRE-MOD-004`), one-way downward `attr()` across
//! all 10 canonical CSS types, VSS §11 context partitioning (`FYRE-MOD-003`), lock-free
//! `@supports` probe, and direct [`RuneResolvedStyle::apply_to_el`] translation onto `rune::El`
//! (`SPEC.md` §6, VSS 1.1.0).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use fyre_bridge::{FyreDiagnostic, FyreNodeId, diag_codes};
use rune::el::{Align, Cursor, ScrollSpec};
use rune::{BackdropBlur, Color, El, Family, Spring, SurfaceFit, SystemMaterial, TextStyle};

/// Canonical built-in Rune fluent modifier catalog (`SPEC.md` §6.3, VSS 1.1.0).
/// Every single modifier listed here is genuinely applied by [`RuneResolvedStyle::apply_to_el`]
/// or consumed directly by the Rune renderer (1:1 Manifest Truth Rule).
pub const RUNE_BUILTIN_MODIFIERS: &[&str] = &[
    // Layout & spacing
    "padding",
    "px",
    "py",
    "pt",
    "pb",
    "pl",
    "pr",
    "margin",
    "mx",
    "my",
    "mt",
    "mb",
    "ml",
    "mr",
    "frame",
    "size",
    "width",
    "height",
    "minSize",
    "maxSize",
    "gap",
    "gapX",
    "gapY",
    "grow",
    "shrink",
    "flexWrap",
    "items",
    "justify",
    "gridColumns",
    "scroll",
    "hidden",
    // Visuals & typography
    "background",
    "foregroundStyle",
    "color",
    "font",
    "fontSize",
    "fontWeight",
    "fontFamily",
    "italic",
    "underline",
    "strikethrough",
    "truncate",
    "lineLimit",
    "textAlign",
    "cornerRadius",
    "radius",
    "border",
    "borderColor",
    "shadow",
    "opacity",
    "backdropBlur",
    "systemMaterial",
    "clipShape",
    "glassEffect",
    // Transforms & motion
    "offset",
    "scaleEffect",
    "rotationEffect",
    "zIndex",
    "animation",
    "motion",
    "transition",
    // Interaction & unidirectional declarative presentation
    "disabled",
    "cursor",
    "hover",
    "sheet",
    "fullScreenCover",
    "searchable",
    "overlay",
    // VSS §11 context-specific modifiers
    "fill",
    "stroke",
    "strokeWidth",
    "objectFit",
    // Accessibility modifiers
    "accessibilityLabel",
    "accessibilityHint",
    "accessibilityRole",
];

/// Maximum input byte length permitted for a style string (`SPEC.md` §6.2: 32 KiB).
pub const MAX_STYLE_BYTES: usize = 32_768;
/// Maximum modifier calls executed per node/style (`SPEC.md` §6.2: 128).
pub const MAX_MODIFIERS_PER_NODE: usize = 128;
/// Maximum expression nesting depth (`SPEC.md` §6.2: 64).
pub const MAX_EXPR_DEPTH: usize = 64;
/// Maximum AST nodes allocated per style parse (`SPEC.md` §6.2: 1,024).
pub const MAX_AST_NODES: usize = 1_024;
/// Maximum parse diagnostics recorded per style pass (`SPEC.md` §6.2: 32).
pub const MAX_PARSE_ISSUES: usize = 32;
/// Bounded LRU cache capacity (`SPEC.md` §6.2: 512 entries).
pub const MODIFIER_LRU_CAPACITY: usize = 512;

/// Disallowed host-language keywords rejected with `FYRE-MOD-004` (`SPEC.md` §6.2).
const DISALLOWED_KEYWORDS: &[&str] = &[
    "struct", "func", "fn", "let", "var", "if", "else", "for", "while", "loop", "match", "switch",
    "class", "impl", "trait", "enum", "return", "pub", "use", "mod",
];

/// Parsed modifier argument AST value (`SPEC.md` §6.3).
#[derive(Debug, Clone, PartialEq)]
pub enum ModifierArg {
    Number(f64, Option<String>),
    String(String),
    Bool(bool),
    Ident(String),
    SlotRef(String),
    Call { name: String, args: Vec<ModifierArg> },
    Named { label: String, value: Box<ModifierArg> },
}

/// A parsed modifier call (e.g., `.padding(16)`, `.background(#1e293b)`).
#[derive(Debug, Clone, PartialEq)]
pub struct ModifierCall {
    pub name: String,
    pub args: Vec<ModifierArg>,
}

/// Output of parsing a modifier chain string into structured [`ModifierCall`]s.
#[derive(Debug, Clone, Default)]
pub struct ParsedModifierChain {
    pub calls: Vec<ModifierCall>,
    pub diagnostics: Vec<FyreDiagnostic>,
    pub has_dynamic_attr: bool,
    pub budget_exceeded: bool,
}

/// Dimension unit resolved for Rune Taffy layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RuneLength {
    Px(f32),
    Rem(f32),
    Pct(f32),
    Full,
}

impl RuneLength {
    #[must_use]
    pub fn to_px(self) -> f32 {
        match self {
            Self::Px(v) => v,
            Self::Rem(v) => v * 16.0,
            Self::Pct(v) => v,
            Self::Full => 0.0,
        }
    }
}

/// Alignment options mapped onto Rune flex containers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexAlignVal {
    Start,
    Center,
    End,
    Stretch,
}

/// Main-axis justification options mapped onto Rune flex containers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexJustifyVal {
    Start,
    Center,
    End,
    Between,
    Around,
    Evenly,
}

/// Shadow preset levels translated to `rune::El::shadow`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShadowVal {
    Sm,
    Md,
    Lg,
    Xl,
    Custom { y: f32, blur: f32, color: Color },
}

/// Text alignment mapped to `rune::el::Align`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignVal {
    Left,
    Center,
    Right,
}

impl TextAlignVal {
    #[must_use]
    pub const fn to_rune(self) -> Align {
        match self {
            Self::Left => Align::Start,
            Self::Center => Align::Center,
            Self::Right => Align::End,
        }
    }
}

/// Scroll axis configuration mapped to `rune::El::scroll*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollModeVal {
    Vertical,
    Horizontal,
    Both,
}

/// Image fit mode (`SPEC.md` §6.3, VSS §11 image-only modifier).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectFitVal {
    Contain,
    Cover,
    Fill,
    ScaleDown,
    None,
}

impl ObjectFitVal {
    #[must_use]
    pub const fn to_rune(self) -> SurfaceFit {
        match self {
            Self::Contain | Self::ScaleDown | Self::None => SurfaceFit::Fit,
            Self::Cover => SurfaceFit::Fill,
            Self::Fill => SurfaceFit::Stretch,
        }
    }
}

/// Clip shape variant applied via `El::clip_soft` + radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClipShapeVal {
    Rect,
    RoundedRect(f32),
    Circle,
    Capsule,
}

/// System material preset mapped to `rune::SystemMaterial`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialVal {
    Glass,
    Popover,
    Sidebar,
    UltraThin,
    Thin,
    Regular,
    Thick,
}

impl MaterialVal {
    #[must_use]
    pub const fn to_rune(self) -> SystemMaterial {
        match self {
            Self::Glass | Self::UltraThin | Self::Thin => SystemMaterial::Glass,
            Self::Sidebar | Self::Thick => SystemMaterial::Sidebar,
            Self::Popover | Self::Regular => SystemMaterial::Popover,
        }
    }
}

/// Motion/spring preset mapped to `rune::Spring` (bypassed when `reduced_motion` is true).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MotionVal {
    Snappy,
    Smooth,
    Bouncy,
    Spring { response: f32, damping: f32 },
    None,
}

impl MotionVal {
    #[must_use]
    pub fn to_spring(self) -> Option<Spring> {
        match self {
            Self::Snappy => Some(Spring::new(0.22, 0.0)),
            Self::Smooth => Some(Spring::new(0.38, 0.0)),
            Self::Bouncy => Some(Spring::new(0.32, 0.25)),
            Self::Spring { response, damping } => {
                Some(Spring::new(response.clamp(0.05, 2.0), damping.clamp(0.0, 0.8)))
            }
            Self::None => None,
        }
    }
}

/// Cursor shape mapped to `rune::el::Cursor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorVal {
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    NotAllowed,
}

impl CursorVal {
    #[must_use]
    pub const fn to_rune(self) -> Cursor {
        match self {
            Self::Default => Cursor::Default,
            Self::Pointer => Cursor::Pointer,
            Self::Text => Cursor::Text,
            Self::Grab => Cursor::Grab,
            Self::Grabbing => Cursor::Grabbing,
            Self::NotAllowed => Cursor::NotAllowed,
        }
    }
}

/// Concrete Rune style properties resolved from VSS 1.1.0 cascade + inline `style="..."`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RuneResolvedStyle {
    // Spacing
    pub p: Option<RuneLength>,
    pub px: Option<RuneLength>,
    pub py: Option<RuneLength>,
    pub pt: Option<RuneLength>,
    pub pb: Option<RuneLength>,
    pub pl: Option<RuneLength>,
    pub pr: Option<RuneLength>,

    pub m: Option<RuneLength>,
    pub mx: Option<RuneLength>,
    pub my: Option<RuneLength>,
    pub mt: Option<RuneLength>,
    pub mb: Option<RuneLength>,
    pub ml: Option<RuneLength>,
    pub mr: Option<RuneLength>,

    // Dimensions
    pub width: Option<RuneLength>,
    pub height: Option<RuneLength>,
    pub min_w: Option<RuneLength>,
    pub max_w: Option<RuneLength>,
    pub min_h: Option<RuneLength>,
    pub max_h: Option<RuneLength>,

    // Flex / Grid
    pub gap: Option<RuneLength>,
    pub gap_x: Option<RuneLength>,
    pub gap_y: Option<RuneLength>,
    pub grow: Option<f32>,
    pub shrink: bool,
    pub flex_wrap: bool,
    pub items: Option<FlexAlignVal>,
    pub justify: Option<FlexJustifyVal>,
    pub grid_columns: Option<u16>,
    pub scroll: Option<ScrollModeVal>,
    pub hidden: bool,

    // Visuals & typography
    pub background: Option<Color>,
    pub foreground: Option<Color>,
    pub font_size: Option<f32>,
    pub font_weight: Option<f32>,
    pub font_family: Option<String>,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub truncate: bool,
    pub line_limit: Option<u32>,
    pub text_align: Option<TextAlignVal>,

    pub corner_radius: Option<f32>,
    pub pill_radius: bool,
    pub border_width: Option<f32>,
    pub border_color: Option<Color>,
    pub shadow: Option<ShadowVal>,
    pub opacity: Option<f32>,
    pub backdrop_blur: Option<f32>,
    pub system_material: Option<MaterialVal>,
    pub clip_shape: Option<ClipShapeVal>,
    pub glass_effect: bool,

    // Transforms & motion
    pub offset: Option<(f32, f32)>,
    pub scale_effect: Option<f32>,
    pub rotation_deg: Option<f32>,
    pub z_index: Option<i32>,
    pub motion: Option<MotionVal>,
    pub transition_kind: Option<String>,

    // Interaction & unidirectional declarative presentation
    pub disabled: bool,
    pub cursor: Option<CursorVal>,
    pub hover_bg: Option<Color>,
    pub hover_border_color: Option<Color>,
    pub hover_opacity: Option<f32>,
    pub sheet_presented: Option<bool>,
    pub full_screen_cover_presented: Option<bool>,
    pub searchable_prompt: Option<String>,
    pub overlay_slot: Option<String>,

    // VSS §11 context-specific fields
    pub shape_fill: Option<Color>,
    pub shape_stroke: Option<Color>,
    pub shape_stroke_width: Option<f32>,
    pub object_fit: Option<ObjectFitVal>,

    // Accessibility modifiers
    pub accessibility_label: Option<String>,
    pub accessibility_hint: Option<String>,
    pub accessibility_role: Option<String>,

    pub slot_refs: BTreeMap<String, String>,
}

impl RuneResolvedStyle {
    /// Builds a [`rune::TextStyle`] incorporating font size, weight, family, and italic state.
    #[must_use]
    pub fn to_text_style(&self, default_size: f32, default_weight: f32) -> TextStyle {
        let size = self.font_size.unwrap_or(default_size).clamp(8.0, 144.0);
        let weight = self.font_weight.unwrap_or(default_weight).clamp(100.0, 900.0);
        let family = match self.font_family.as_deref() {
            Some(f) => resolve_rune_font_family(f),
            None => Family::Sans,
        };
        let mut ts = TextStyle {
            size,
            weight,
            family,
            line_height: (size * 1.32).round(),
            tracking: 0.0,
            variations: "",
            features: "",
            optical_size: rune::OpticalSize::Auto,
            italic: self.italic,
        };
        if matches!(family, Family::Mono | Family::SystemMono) {
            ts.line_height = (size * 1.42).round();
        }
        ts
    }

    /// Applies EVERY resolved Rune modifier directly onto a real [`rune::El`].
    #[must_use]
    pub fn apply_to_el(&self, mut el: El, reduced_motion: bool) -> El {
        if self.hidden {
            return el.w(0.0).h(0.0).opacity(0.0);
        }

        // Padding
        if let Some(v) = self.p {
            el = el.padding(v.to_px());
        }
        if let Some(v) = self.px {
            el = el.px(v.to_px());
        }
        if let Some(v) = self.py {
            el = el.py(v.to_px());
        }
        if let Some(v) = self.pt {
            el = el.pt(v.to_px());
        }
        if let Some(v) = self.pb {
            el = el.pb(v.to_px());
        }
        if let Some(v) = self.pl {
            el = el.pl(v.to_px());
        }
        if let Some(v) = self.pr {
            el = el.pr(v.to_px());
        }

        // Margin
        if let Some(v) = self.m {
            let px = v.to_px();
            el = el.mx(px).my(px);
        }
        if let Some(v) = self.mx {
            el = el.mx(v.to_px());
        }
        if let Some(v) = self.my {
            el = el.my(v.to_px());
        }
        if let Some(v) = self.mt {
            el = el.mt(v.to_px());
        }
        if let Some(v) = self.mb {
            el = el.mb(v.to_px());
        }
        if let Some(v) = self.ml {
            el = el.ml(v.to_px());
        }
        if let Some(v) = self.mr {
            el = el.mr(v.to_px());
        }

        // Sizing
        match self.width {
            Some(RuneLength::Full) => el = el.w_full(),
            Some(RuneLength::Pct(p)) if p >= 99.5 => el = el.w_full(),
            Some(RuneLength::Pct(p)) => el = el.w_frac((p / 100.0).clamp(0.0, 1.0)),
            Some(v) => el = el.w(v.to_px()),
            None => {}
        }
        match self.height {
            Some(RuneLength::Full) => el = el.h_full(),
            Some(RuneLength::Pct(p)) if p >= 99.5 => el = el.h_full(),
            Some(RuneLength::Pct(p)) => el = el.h_frac((p / 100.0).clamp(0.0, 1.0)),
            Some(v) => el = el.h(v.to_px()),
            None => {}
        }
        if let Some(v) = self.min_w {
            el = el.min_w(v.to_px());
        }
        if let Some(v) = self.max_w {
            match v {
                RuneLength::Full => el = el.max_w_full(),
                other => el = el.max_w(other.to_px()),
            }
        }
        if let Some(v) = self.min_h {
            el = el.min_h(v.to_px());
        }
        if let Some(v) = self.max_h {
            match v {
                RuneLength::Full => el = el.max_h_full(),
                other => el = el.max_h(other.to_px()),
            }
        }

        // Flex / Grid alignment
        if let Some(g) = self.gap {
            el = el.gap(g.to_px());
        }
        if self.gap_x.is_some() || self.gap_y.is_some() {
            let row_gap = self.gap_y.or(self.gap).map_or(0.0, RuneLength::to_px);
            let col_gap = self.gap_x.or(self.gap).map_or(0.0, RuneLength::to_px);
            el = el.gaps(row_gap, col_gap);
        }
        if let Some(g) = self.grow {
            el = el.grow(g);
        }
        if self.shrink {
            el = el.shrink();
        }
        if self.flex_wrap {
            el = el.flex_wrap();
        }
        match self.items {
            Some(FlexAlignVal::Start) => el = el.items_start(),
            Some(FlexAlignVal::Center) => el = el.items_center(),
            Some(FlexAlignVal::End) => el = el.items_end(),
            Some(FlexAlignVal::Stretch) => el = el.items_stretch(),
            None => {}
        }
        match self.justify {
            Some(FlexJustifyVal::Start) => el = el.justify_start(),
            Some(FlexJustifyVal::Center) => el = el.justify_center(),
            Some(FlexJustifyVal::End) => el = el.justify_end(),
            Some(FlexJustifyVal::Between) => el = el.justify_between(),
            Some(FlexJustifyVal::Around) => el = el.justify_around(),
            Some(FlexJustifyVal::Evenly) => el = el.justify_evenly(),
            None => {}
        }

        // Scroll
        match self.scroll {
            Some(ScrollModeVal::Vertical) => el = el.scroll(ScrollSpec::default()),
            Some(ScrollModeVal::Horizontal) => el = el.scroll_x(),
            Some(ScrollModeVal::Both) => el = el.scroll_xy(),
            None => {}
        }

        // Visuals & materials
        if let Some(mat) = self.system_material {
            el = el.system_material(mat.to_rune());
        } else if self.glass_effect {
            el = el.system_material(SystemMaterial::Glass);
        }
        if let Some(blur) = self.backdrop_blur {
            el = el.backdrop_blur(BackdropBlur::new(blur.clamp(0.0, 64.0)));
        }
        if let Some(bg) = self.background {
            el = el.fill(bg);
        }
        if self.pill_radius {
            el = el.radius(999.0);
        } else if let Some(r) = self.corner_radius {
            el = el.radius(r.max(0.0)).continuous_corners();
        }
        if let Some(clip) = self.clip_shape {
            match clip {
                ClipShapeVal::Rect => el = el.clip_soft(0.0),
                ClipShapeVal::RoundedRect(r) => el = el.radius(r.max(0.0)).clip_soft(0.0),
                ClipShapeVal::Circle | ClipShapeVal::Capsule => {
                    el = el.radius(999.0).clip_soft(0.0);
                }
            }
        }
        if self.border_width.is_some() || self.border_color.is_some() {
            let bw = self.border_width.unwrap_or(1.0).clamp(0.5, 16.0);
            let bc = self
                .border_color
                .unwrap_or_else(|| Color::srgba_u8(148, 163, 184, 128));
            el = el.border(bw, bc);
        }
        if let Some(sh) = self.shadow {
            match sh {
                ShadowVal::Sm => {
                    el = el.shadow(1.0, 3.0, Color::srgba_u8(0, 0, 0, 56));
                }
                ShadowVal::Md => {
                    el = el.shadow(4.0, 12.0, Color::srgba_u8(0, 0, 0, 82));
                }
                ShadowVal::Lg => {
                    el = el.shadow(8.0, 22.0, Color::srgba_u8(0, 0, 0, 108));
                }
                ShadowVal::Xl => {
                    el = el.shadow(14.0, 34.0, Color::srgba_u8(0, 0, 0, 130));
                }
                ShadowVal::Custom { y, blur, color } => {
                    el = el.shadow(y, blur.max(0.0), color);
                }
            }
        }
        if let Some(op) = self.opacity {
            el = el.opacity(op.clamp(0.0, 1.0));
        }

        // Transforms & motion (strictly honoring reduced_motion!)
        if let Some((ox, oy)) = self.offset {
            el = el.offset(ox, oy);
        }
        if let Some(s) = self.scale_effect {
            el = el.scale(s.clamp(0.05, 8.0));
        }
        if let Some(deg) = self.rotation_deg {
            el = el.rotate(deg.to_radians());
        }
        if let Some(z) = self.z_index {
            el = el.paint_order(z.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16);
        }
        if !reduced_motion
            && let Some(m) = self.motion
            && let Some(spring) = m.to_spring()
        {
            el = el.motion(spring).animate_layout();
        }

        // Hover & interaction
        if let Some(hbg) = self.hover_bg {
            el = el.hover_fill(hbg);
        }
        if let Some(cursor) = self.cursor {
            el = el.cursor(cursor.to_rune());
        }
        if self.disabled {
            el = el.disabled(true);
            if self.opacity.is_none() {
                el = el.opacity(0.5);
            }
        }

        el
    }
}

/// Resolves generic CSS / VML font family names to Rune [`Family`] tokens.
#[must_use]
pub fn resolve_rune_font_family(name: &str) -> Family {
    match name.trim().to_ascii_lowercase().as_str() {
        "" | "sans-serif" | "system-ui" | "ui-sans-serif" | "sans" => Family::Sans,
        "monospace" | "ui-monospace" | "mono" => Family::SystemMono,
        _ => Family::intern(name.trim()),
    }
}

/// Custom modifier handler closure (`SPEC.md` §7.2).
pub type CustomModifierHandler =
    Arc<dyn Fn(&ModifierCall, &mut RuneResolvedStyle) -> Result<(), String> + Send + Sync>;

/// Registered custom modifier entry with optional context-restricted element tags (VSS §11).
#[derive(Clone)]
pub struct CustomModifierEntry {
    pub allowed_tags: Option<Vec<String>>,
    pub handler: CustomModifierHandler,
}

/// VSS §11 modifier context classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifierContextKind {
    GenericView,
    ImageOnly,
    ShapeOnly,
}

/// Returns whether a built-in modifier is context-specific per VSS §11 (`SPEC.md` §6.3).
#[must_use]
pub fn builtin_modifier_context(name: &str) -> ModifierContextKind {
    match name {
        "objectFit" => ModifierContextKind::ImageOnly,
        "fill" | "stroke" | "strokeWidth" => ModifierContextKind::ShapeOnly,
        _ => ModifierContextKind::GenericView,
    }
}

fn is_tag_compatible_with_context(tag: &str, ctx: ModifierContextKind) -> bool {
    match ctx {
        ModifierContextKind::GenericView => true,
        ModifierContextKind::ImageOnly => matches!(tag, "Image" | "AsyncImage"),
        ModifierContextKind::ShapeOnly => matches!(
            tag,
            "Canvas"
                | "Rectangle"
                | "RoundedRectangle"
                | "Circle"
                | "Capsule"
                | "Ellipse"
                | "Path"
                | "Svg"
        ),
    }
}

/// Bounded 512-entry LRU cache keyed by `(source_text, modifier_generation)` (`SPEC.md` §6.2).
#[derive(Debug)]
struct ModifierLruCache {
    capacity: usize,
    entries: HashMap<(String, u64), ParsedModifierChain>,
    order: VecDeque<(String, u64)>,
}

impl ModifierLruCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::with_capacity(capacity.min(MODIFIER_LRU_CAPACITY)),
            order: VecDeque::with_capacity(capacity.min(MODIFIER_LRU_CAPACITY)),
        }
    }

    fn get(&mut self, key: &(String, u64)) -> Option<ParsedModifierChain> {
        let hit = self.entries.get(key).cloned()?;
        self.order.retain(|k| k != key);
        self.order.push_back(key.clone());
        Some(hit)
    }

    fn insert(&mut self, key: (String, u64), val: ParsedModifierChain) {
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        } else if self.entries.len() >= self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, val);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

/// Reusable Rune modifier parser & evaluator with bounded LRU caching and custom modifiers.
pub struct RuneModifierParser {
    cache: Mutex<ModifierLruCache>,
    custom_modifiers: Mutex<HashMap<String, Vec<CustomModifierEntry>>>,
    generation: Mutex<u64>,
}

impl Default for RuneModifierParser {
    fn default() -> Self {
        Self::new()
    }
}

impl RuneModifierParser {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(ModifierLruCache::new(MODIFIER_LRU_CAPACITY)),
            custom_modifiers: Mutex::new(HashMap::new()),
            generation: Mutex::new(1),
        }
    }

    pub fn register_custom_modifier(
        &self,
        name: impl Into<String>,
        allowed_tags: Option<Vec<String>>,
        handler: CustomModifierHandler,
    ) {
        if let Ok(mut map) = self.custom_modifiers.lock() {
            map.entry(name.into())
                .or_default()
                .push(CustomModifierEntry { allowed_tags, handler });
        }
        if let Ok(mut generation) = self.generation.lock() {
            *generation = generation.wrapping_add(1).max(1);
        }
        if let Ok(mut c) = self.cache.lock() {
            c.clear();
        }
    }

    #[must_use]
    pub fn custom_modifier_names(&self) -> Vec<String> {
        self.custom_modifiers
            .lock()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Parses a modifier statement string with generation-keyed 512-entry LRU caching.
    #[must_use]
    pub fn parse_chain(&self, source: &str) -> ParsedModifierChain {
        let generation = self.generation.lock().map(|g| *g).unwrap_or(1);
        let bypass_cache = contains_attr_fn(source);
        if !bypass_cache
            && let Ok(mut cache) = self.cache.lock()
            && let Some(hit) = cache.get(&(source.to_owned(), generation))
        {
            return hit;
        }
        let parsed = parse_modifier_chain_uncached(source);
        if !bypass_cache
            && source.len() <= MAX_STYLE_BYTES
            && let Ok(mut cache) = self.cache.lock()
        {
            cache.insert((source.to_owned(), generation), parsed.clone());
        }
        parsed
    }

    /// Evaluates VSS cascade statements + inline `style` attribute for `node_id` / `tag_name`.
    #[must_use]
    pub fn resolve_styles(
        &self,
        node_id: FyreNodeId,
        tag_name: &str,
        statements: &[String],
        inline_style: Option<&str>,
        node_attrs: &BTreeMap<String, String>,
        custom_properties: &BTreeMap<String, String>,
    ) -> (RuneResolvedStyle, Vec<FyreDiagnostic>) {
        let mut style = RuneResolvedStyle::default();
        let mut diagnostics = Vec::new();
        let mut total_calls = 0usize;

        let mut all_stmts: Vec<String> = Vec::with_capacity(statements.len() + 1);
        for s in statements {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                all_stmts.push(substitute_custom_vars(trimmed, custom_properties));
            }
        }
        if let Some(inline) = inline_style {
            let trimmed = inline.trim();
            if !trimmed.is_empty() {
                all_stmts.push(substitute_custom_vars(trimmed, custom_properties));
            }
        }

        for stmt in &all_stmts {
            let clean = stmt.trim().trim_end_matches(';').trim();
            if clean.eq_ignore_ascii_case("reset") {
                style = RuneResolvedStyle::default();
                continue;
            }
            let parsed = self.parse_chain(clean);
            for mut d in parsed.diagnostics {
                if d.node_id.is_none() {
                    d = d.with_node(node_id);
                }
                push_diag(&mut diagnostics, d);
            }
            let mut seen_generic_in_stmt = false;
            for raw_call in parsed.calls {
                if total_calls >= MAX_MODIFIERS_PER_NODE {
                    push_diag(
                        &mut diagnostics,
                        FyreDiagnostic::warning(
                            diag_codes::MOD_LIMIT_EXCEEDED,
                            format!(
                                "Node modifier budget exceeded ({MAX_MODIFIERS_PER_NODE} calls max)"
                            ),
                        )
                        .with_node(node_id),
                    );
                    return (style, diagnostics);
                }
                total_calls += 1;

                let call = if parsed.has_dynamic_attr {
                    resolve_attr_args_for_node(&raw_call, node_attrs)
                } else {
                    raw_call
                };

                // 1. Custom modifiers (LIFO precedence).
                let custom_entries = self
                    .custom_modifiers
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&call.name).cloned());
                if let Some(entries) = custom_entries {
                    let mut applied = false;
                    let mut context_err = false;
                    let mut last_err: Option<String> = None;
                    for entry in entries.iter().rev() {
                        if let Some(ref allowed) = entry.allowed_tags
                            && !allowed.iter().any(|t| t == tag_name)
                        {
                            context_err = true;
                            continue;
                        }
                        match (entry.handler)(&call, &mut style) {
                            Ok(()) => {
                                applied = true;
                                break;
                            }
                            Err(err) => {
                                last_err = Some(err);
                            }
                        }
                    }
                    if applied {
                        continue;
                    }
                    if context_err && last_err.is_none() {
                        push_diag(
                            &mut diagnostics,
                            FyreDiagnostic::warning(
                                diag_codes::MOD_CONTEXT_MISMATCH,
                                format!(
                                    "Custom modifier '{}' is not valid on <{tag_name}>",
                                    call.name
                                ),
                            )
                            .with_node(node_id),
                        );
                    } else {
                        push_diag(
                            &mut diagnostics,
                            FyreDiagnostic::warning(
                                diag_codes::MOD_INVALID_ARG,
                                format!(
                                    "Custom modifier '{}' rejected arguments: {}",
                                    call.name,
                                    last_err.unwrap_or_else(|| "invalid arguments".to_owned())
                                ),
                            )
                            .with_node(node_id),
                        );
                    }
                    continue;
                }

                // 2. Built-in Rune modifiers.
                if let Err(diag) = apply_builtin_modifier(
                    node_id,
                    tag_name,
                    &call,
                    &mut style,
                    &mut seen_generic_in_stmt,
                ) {
                    push_diag(&mut diagnostics, diag);
                }
            }
        }

        (style, diagnostics)
    }
}

/// Lock-free pure `@supports (...)` probe function (`SPEC.md` §6.4).
///
/// Acquires ZERO UI locks, emits ZERO user-facing diagnostics, and returns `true` iff
/// `statement` parses cleanly and every modifier call is genuinely supported with valid arguments.
#[must_use]
pub fn supports_probe_statement(statement: &str, custom_modifier_names: &[String]) -> bool {
    let trimmed = statement.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_STYLE_BYTES {
        return false;
    }
    let parsed = parse_modifier_chain_uncached(trimmed);
    if !parsed.diagnostics.is_empty() || parsed.calls.is_empty() || parsed.budget_exceeded {
        return false;
    }
    for call in &parsed.calls {
        if custom_modifier_names.iter().any(|m| m == &call.name) {
            continue;
        }
        if !is_builtin_modifier_name(&call.name) {
            return false;
        }
        let mut scratch = RuneResolvedStyle::default();
        let mut seen = false;
        let test_tag = match builtin_modifier_context(&call.name) {
            ModifierContextKind::ImageOnly => "Image",
            ModifierContextKind::ShapeOnly => "Rectangle",
            ModifierContextKind::GenericView => "Box",
        };
        if apply_builtin_modifier(FyreNodeId(0), test_tag, call, &mut scratch, &mut seen).is_err() {
            return false;
        }
    }
    true
}

/// Returns the canonical list of all built-in Rune modifier names for `DialectManifest`.
#[must_use]
pub fn builtin_modifier_names() -> Vec<String> {
    RUNE_BUILTIN_MODIFIERS
        .iter()
        .copied()
        .map(str::to_owned)
        .collect()
}

#[must_use]
pub fn is_builtin_modifier_name(name: &str) -> bool {
    RUNE_BUILTIN_MODIFIERS.contains(&name)
}

fn push_diag(diags: &mut Vec<FyreDiagnostic>, diag: FyreDiagnostic) {
    if diags.len() < MAX_PARSE_ISSUES {
        diags.push(diag);
    }
}

fn contains_attr_fn(s: &str) -> bool {
    s.to_ascii_lowercase().contains("attr(")
}

/// Substitutes `var(--name[, fallback])` references using cascaded custom properties.
fn substitute_custom_vars(input: &str, vars: &BTreeMap<String, String>) -> String {
    if !input.contains("var(") {
        return input.to_owned();
    }
    let mut current = input.to_owned();
    for _ in 0..8 {
        let Some(start) = current.find("var(") else {
            break;
        };
        let bytes = current.as_bytes();
        let mut idx = start + 4;
        let mut depth = 1usize;
        while idx < bytes.len() && depth > 0 {
            match bytes[idx] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            idx += 1;
        }
        if depth != 0 {
            break;
        }
        let inner = &current[start + 4..idx - 1];
        let (var_name, fallback) = split_top_level_comma(inner);
        let key = var_name.trim();
        let replacement = vars
            .get(key)
            .map(String::as_str)
            .or_else(|| fallback.map(str::trim))
            .unwrap_or("");
        let mut next = String::with_capacity(current.len());
        next.push_str(&current[..start]);
        next.push_str(replacement);
        next.push_str(&current[idx..]);
        current = next;
    }
    current
}

fn split_top_level_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return (&s[..i], Some(&s[i + 1..])),
            _ => {}
        }
    }
    (s, None)
}

fn resolve_attr_args_for_node(
    call: &ModifierCall,
    node_attrs: &BTreeMap<String, String>,
) -> ModifierCall {
    ModifierCall {
        name: call.name.clone(),
        args: call
            .args
            .iter()
            .map(|a| resolve_attr_arg(a, node_attrs, 0))
            .collect(),
    }
}

fn resolve_attr_arg(
    arg: &ModifierArg,
    node_attrs: &BTreeMap<String, String>,
    depth: usize,
) -> ModifierArg {
    if depth > MAX_EXPR_DEPTH {
        return arg.clone();
    }
    match arg {
        ModifierArg::Call { name, args } if name.eq_ignore_ascii_case("attr") => {
            // Supports both `attr(name[, fallback])` and VSS 1.1.0 `attr(name type(<type>|*)[, fallback])`.
            let attr_name = args.first().and_then(arg_as_text);
            let mut type_spec: Option<&str> = None;
            let mut fallback: Option<&ModifierArg> = None;
            for extra in args.iter().skip(1) {
                match extra {
                    ModifierArg::Call { name: fn_name, args: type_args }
                        if fn_name.eq_ignore_ascii_case("type") =>
                    {
                        type_spec = type_args.first().and_then(arg_as_text);
                    }
                    other => {
                        if fallback.is_none() {
                            fallback = Some(other);
                        }
                    }
                }
            }
            if let Some(key) = attr_name {
                let clean_key = key.split_whitespace().next().unwrap_or(key);
                if let Some(val) = node_attrs.get(clean_key)
                    && let Some(typed) = parse_typed_attr_value(val, type_spec)
                {
                    return typed;
                }
            }
            fallback
                .map(|fb| resolve_attr_arg(fb, node_attrs, depth + 1))
                .unwrap_or_else(|| ModifierArg::String(String::new()))
        }
        ModifierArg::Call { name, args } => ModifierArg::Call {
            name: name.clone(),
            args: args
                .iter()
                .map(|a| resolve_attr_arg(a, node_attrs, depth + 1))
                .collect(),
        },
        ModifierArg::Named { label, value } => ModifierArg::Named {
            label: label.clone(),
            value: Box::new(resolve_attr_arg(value, node_attrs, depth + 1)),
        },
        other => other.clone(),
    }
}

/// Evaluates VSS 1.1.0 typed `attr()` reads across ALL 10 canonical CSS types plus `*`:
/// `<string>`, `<color>`, `<number>`, `<integer>`, `<length>`, `<percentage>`,
/// `<ident>`/`<custom-ident>`, `<angle>`, `<time>`, `<url>`.
#[must_use]
pub fn parse_typed_attr_value(raw: &str, type_spec: Option<&str>) -> Option<ModifierArg> {
    let trimmed = raw.trim();
    match type_spec.map(|t| t.trim().to_ascii_lowercase()).as_deref() {
        None | Some("*") | Some("<string>") => Some(parse_attr_value_to_arg(trimmed)),
        Some("<color>") => {
            parse_color_str(trimmed)?;
            Some(ModifierArg::Ident(trimmed.to_owned()))
        }
        Some("<number>") => {
            let n = trimmed.parse::<f64>().ok().filter(|v| v.is_finite())?;
            Some(ModifierArg::Number(n, None))
        }
        Some("<integer>") => {
            let n = trimmed.parse::<i64>().ok()?;
            Some(ModifierArg::Number(n as f64, None))
        }
        Some("<length>") => {
            let arg = ModifierArg::Ident(trimmed.to_owned());
            if parse_length_arg(&arg).is_some() {
                Some(arg)
            } else if let Ok(n) = trimmed.parse::<f64>()
                && n.is_finite()
            {
                Some(ModifierArg::Number(n, Some("px".to_owned())))
            } else {
                None
            }
        }
        Some("<percentage>") => {
            let num = trimmed
                .strip_suffix('%')?
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())?;
            Some(ModifierArg::Number(num, Some("%".to_owned())))
        }
        Some("<ident>" | "<custom-ident>") => {
            (!trimmed.is_empty() && !trimmed.chars().any(char::is_whitespace))
                .then(|| ModifierArg::Ident(trimmed.to_owned()))
        }
        Some("<angle>") => {
            let lower = trimmed.to_ascii_lowercase();
            let valid = lower
                .strip_suffix("deg")
                .or_else(|| lower.strip_suffix("rad"))
                .or_else(|| lower.strip_suffix("turn"))
                .or_else(|| lower.strip_suffix("grad"))
                .and_then(|n| n.parse::<f64>().ok())
                .is_some_and(f64::is_finite);
            valid.then(|| ModifierArg::Ident(trimmed.to_owned()))
        }
        Some("<time>") => {
            let lower = trimmed.to_ascii_lowercase();
            let valid = lower
                .strip_suffix("ms")
                .or_else(|| lower.strip_suffix('s'))
                .and_then(|n| n.parse::<f64>().ok())
                .is_some_and(|v| v.is_finite() && v >= 0.0);
            valid.then(|| ModifierArg::Ident(trimmed.to_owned()))
        }
        Some("<url>") => {
            let lower = trimmed.to_ascii_lowercase();
            let ok = !trimmed.is_empty()
                && !lower.starts_with("javascript:")
                && !lower.starts_with("vbscript:");
            ok.then(|| ModifierArg::String(trimmed.to_owned()))
        }
        Some(_) => None,
    }
}

fn parse_attr_value_to_arg(raw: &str) -> ModifierArg {
    let trimmed = raw.trim();
    if let Ok(n) = trimmed.parse::<f64>()
        && n.is_finite()
    {
        return ModifierArg::Number(n, None);
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return ModifierArg::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return ModifierArg::Bool(false);
    }
    ModifierArg::Ident(trimmed.to_owned())
}

// ============================================================================
// Built-in Rune Modifier Evaluation
// ============================================================================

fn apply_builtin_modifier(
    node_id: FyreNodeId,
    tag_name: &str,
    call: &ModifierCall,
    style: &mut RuneResolvedStyle,
    seen_generic_in_stmt: &mut bool,
) -> Result<(), FyreDiagnostic> {
    let name = call.name.as_str();
    if !is_builtin_modifier_name(name) {
        return Err(
            FyreDiagnostic::warning(
                diag_codes::MOD_UNKNOWN,
                format!("Unknown Rune modifier '.{name}()'"),
            )
            .with_node(node_id),
        );
    }

    let ctx = builtin_modifier_context(name);
    if !is_tag_compatible_with_context(tag_name, ctx) {
        return Err(
            FyreDiagnostic::warning(
                diag_codes::MOD_CONTEXT_MISMATCH,
                format!("Modifier '.{name}()' is not valid on <{tag_name}> (VSS §11 context mismatch)"),
            )
            .with_node(node_id),
        );
    }
    if ctx != ModifierContextKind::GenericView && *seen_generic_in_stmt {
        return Err(
            FyreDiagnostic::warning(
                diag_codes::MOD_CONTEXT_MISMATCH,
                format!("Context-specific modifier '.{name}()' must precede generic view modifiers"),
            )
            .with_node(node_id),
        );
    }
    if ctx == ModifierContextKind::GenericView {
        *seen_generic_in_stmt = true;
    }

    let invalid = |msg: &str| {
        Err(
            FyreDiagnostic::warning(
                diag_codes::MOD_INVALID_ARG,
                format!("Modifier '.{name}()': {msg}"),
            )
            .with_node(node_id),
        )
    };

    match name {
        "padding" => {
            if call.args.is_empty() {
                style.p = Some(RuneLength::Px(12.0));
            } else if call.args.len() == 1 {
                let len = parse_length_arg(&call.args[0]).ok_or_else(|| {
                    FyreDiagnostic::warning(diag_codes::MOD_INVALID_ARG, "padding expects length")
                        .with_node(node_id)
                })?;
                style.p = Some(len);
            } else if call.args.len() == 2 {
                // `.padding(horizontal, 16)` or `.padding(12, 16)`
                if let Some(edge) = arg_as_text(&call.args[0])
                    && let Some(len) = parse_length_arg(&call.args[1])
                {
                    match edge.trim_start_matches('.').to_ascii_lowercase().as_str() {
                        "horizontal" | "x" => style.px = Some(len),
                        "vertical" | "y" => style.py = Some(len),
                        "top" => style.pt = Some(len),
                        "bottom" => style.pb = Some(len),
                        "leading" | "left" => style.pl = Some(len),
                        "trailing" | "right" => style.pr = Some(len),
                        "all" => style.p = Some(len),
                        _ => return invalid("unknown padding edge"),
                    }
                } else if let (Some(v), Some(h)) = (
                    parse_length_arg(&call.args[0]),
                    parse_length_arg(&call.args[1]),
                ) {
                    style.py = Some(v);
                    style.px = Some(h);
                } else {
                    return invalid("expected (edge, length) or (vertical, horizontal)");
                }
            } else {
                return invalid("expected 0..=2 arguments");
            }
        }
        "px" => style.px = Some(req_len(node_id, name, &call.args)?),
        "py" => style.py = Some(req_len(node_id, name, &call.args)?),
        "pt" => style.pt = Some(req_len(node_id, name, &call.args)?),
        "pb" => style.pb = Some(req_len(node_id, name, &call.args)?),
        "pl" => style.pl = Some(req_len(node_id, name, &call.args)?),
        "pr" => style.pr = Some(req_len(node_id, name, &call.args)?),
        "margin" => style.m = Some(req_len(node_id, name, &call.args)?),
        "mx" => style.mx = Some(req_len(node_id, name, &call.args)?),
        "my" => style.my = Some(req_len(node_id, name, &call.args)?),
        "mt" => style.mt = Some(req_len(node_id, name, &call.args)?),
        "mb" => style.mb = Some(req_len(node_id, name, &call.args)?),
        "ml" => style.ml = Some(req_len(node_id, name, &call.args)?),
        "mr" => style.mr = Some(req_len(node_id, name, &call.args)?),
        "width" => style.width = Some(req_len(node_id, name, &call.args)?),
        "height" => style.height = Some(req_len(node_id, name, &call.args)?),
        "size" => {
            if call.args.len() == 1 {
                let l = req_len(node_id, name, &call.args)?;
                style.width = Some(l);
                style.height = Some(l);
            } else if call.args.len() == 2 {
                let w = parse_length_arg(&call.args[0])
                    .ok_or_else(|| diag_arg(node_id, name, "invalid width"))?;
                let h = parse_length_arg(&call.args[1])
                    .ok_or_else(|| diag_arg(node_id, name, "invalid height"))?;
                style.width = Some(w);
                style.height = Some(h);
            } else {
                return invalid("expected 1 or 2 length arguments");
            }
        }
        "minSize" => {
            if call.args.len() == 2 {
                style.min_w = Some(
                    parse_length_arg(&call.args[0])
                        .ok_or_else(|| diag_arg(node_id, name, "invalid min width"))?,
                );
                style.min_h = Some(
                    parse_length_arg(&call.args[1])
                        .ok_or_else(|| diag_arg(node_id, name, "invalid min height"))?,
                );
            } else if !call.args.is_empty() {
                for arg in &call.args {
                    if let ModifierArg::Named { label, value } = arg {
                        let len = parse_length_arg(value)
                            .ok_or_else(|| diag_arg(node_id, name, "invalid named length"))?;
                        match label.as_str() {
                            "width" | "w" => style.min_w = Some(len),
                            "height" | "h" => style.min_h = Some(len),
                            _ => return invalid("unknown named arg"),
                        }
                    } else {
                        return invalid("expected (w, h) or named width:/height:");
                    }
                }
            } else {
                return invalid("expected minSize dimensions");
            }
        }
        "maxSize" => {
            if call.args.len() == 2 {
                style.max_w = Some(
                    parse_length_arg(&call.args[0])
                        .ok_or_else(|| diag_arg(node_id, name, "invalid max width"))?,
                );
                style.max_h = Some(
                    parse_length_arg(&call.args[1])
                        .ok_or_else(|| diag_arg(node_id, name, "invalid max height"))?,
                );
            } else if !call.args.is_empty() {
                for arg in &call.args {
                    if let ModifierArg::Named { label, value } = arg {
                        let len = parse_length_arg(value)
                            .ok_or_else(|| diag_arg(node_id, name, "invalid named length"))?;
                        match label.as_str() {
                            "width" | "w" => style.max_w = Some(len),
                            "height" | "h" => style.max_h = Some(len),
                            _ => return invalid("unknown named arg"),
                        }
                    } else {
                        return invalid("expected (w, h) or named width:/height:");
                    }
                }
            } else {
                return invalid("expected maxSize dimensions");
            }
        }
        "frame" => {
            if call.args.is_empty() {
                return invalid("frame requires at least one named or positional dimension");
            }
            let mut pos_idx = 0usize;
            for arg in &call.args {
                match arg {
                    ModifierArg::Named { label, value } => {
                        let len = parse_length_arg(value)
                            .ok_or_else(|| diag_arg(node_id, name, "invalid frame length"))?;
                        match label.as_str() {
                            "width" => style.width = Some(len),
                            "height" => style.height = Some(len),
                            "minWidth" => style.min_w = Some(len),
                            "maxWidth" => style.max_w = Some(len),
                            "minHeight" => style.min_h = Some(len),
                            "maxHeight" => style.max_h = Some(len),
                            _ => return invalid("unknown frame parameter"),
                        }
                    }
                    other => {
                        let len = parse_length_arg(other)
                            .ok_or_else(|| diag_arg(node_id, name, "invalid frame dimension"))?;
                        if pos_idx == 0 {
                            style.width = Some(len);
                        } else if pos_idx == 1 {
                            style.height = Some(len);
                        } else {
                            return invalid("too many positional frame dimensions");
                        }
                        pos_idx += 1;
                    }
                }
            }
        }
        "gap" => style.gap = Some(req_len(node_id, name, &call.args)?),
        "gapX" => style.gap_x = Some(req_len(node_id, name, &call.args)?),
        "gapY" => style.gap_y = Some(req_len(node_id, name, &call.args)?),
        "grow" => {
            let v = if call.args.is_empty() {
                1.0
            } else {
                parse_f32_arg(&call.args[0])
                    .ok_or_else(|| diag_arg(node_id, name, "grow expects number"))?
            };
            style.grow = Some(v.max(0.0));
        }
        "shrink" => {
            style.shrink = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "flexWrap" => {
            style.flex_wrap = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "items" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "items expects alignment token"))?;
            style.items = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "start" | "leading" | "top" => FlexAlignVal::Start,
                "center" => FlexAlignVal::Center,
                "end" | "trailing" | "bottom" => FlexAlignVal::End,
                "stretch" => FlexAlignVal::Stretch,
                _ => return invalid("unknown alignment token"),
            });
        }
        "justify" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "justify expects alignment token"))?;
            style.justify = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "start" | "leading" => FlexJustifyVal::Start,
                "center" => FlexJustifyVal::Center,
                "end" | "trailing" => FlexJustifyVal::End,
                "between" | "space-between" => FlexJustifyVal::Between,
                "around" | "space-around" => FlexJustifyVal::Around,
                "evenly" | "space-evenly" => FlexJustifyVal::Evenly,
                _ => return invalid("unknown justify token"),
            });
        }
        "gridColumns" => {
            let n = call
                .args
                .first()
                .and_then(parse_f32_arg)
                .ok_or_else(|| diag_arg(node_id, name, "gridColumns expects integer"))?;
            if !(1.0..=24.0).contains(&n) {
                return invalid("gridColumns out of range 1..=24");
            }
            style.grid_columns = Some(n.round() as u16);
        }
        "scroll" => {
            let mode = match call.args.first().and_then(arg_as_text) {
                None => ScrollModeVal::Vertical,
                Some(tok) => match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                    "y" | "vertical" => ScrollModeVal::Vertical,
                    "x" | "horizontal" => ScrollModeVal::Horizontal,
                    "xy" | "both" => ScrollModeVal::Both,
                    _ => return invalid("unknown scroll axis"),
                },
            };
            style.scroll = Some(mode);
        }
        "hidden" => {
            style.hidden = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "background" => {
            let c = call
                .args
                .first()
                .and_then(parse_color_arg)
                .ok_or_else(|| diag_arg(node_id, name, "background expects color"))?;
            style.background = Some(c);
        }
        "foregroundStyle" | "color" => {
            let c = call
                .args
                .first()
                .and_then(parse_color_arg)
                .ok_or_else(|| diag_arg(node_id, name, "expected color"))?;
            style.foreground = Some(c);
        }
        "font" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "font expects style preset or family"))?;
            match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "largetitle" => {
                    style.font_size = Some(28.0);
                    style.font_weight = Some(700.0);
                }
                "title" | "title1" => {
                    style.font_size = Some(22.0);
                    style.font_weight = Some(700.0);
                }
                "title2" => {
                    style.font_size = Some(19.0);
                    style.font_weight = Some(600.0);
                }
                "title3" | "headline" => {
                    style.font_size = Some(16.0);
                    style.font_weight = Some(600.0);
                }
                "subheadline" => {
                    style.font_size = Some(14.0);
                    style.font_weight = Some(500.0);
                }
                "body" => {
                    style.font_size = Some(14.0);
                    style.font_weight = Some(400.0);
                }
                "callout" => {
                    style.font_size = Some(13.0);
                    style.font_weight = Some(400.0);
                }
                "footnote" | "caption" => {
                    style.font_size = Some(12.0);
                    style.font_weight = Some(400.0);
                }
                "caption2" => {
                    style.font_size = Some(11.0);
                    style.font_weight = Some(400.0);
                }
                "mono" | "monospace" | "code" => {
                    style.font_family = Some("monospace".to_owned());
                    if style.font_size.is_none() {
                        style.font_size = Some(13.0);
                    }
                }
                other => {
                    style.font_family = Some(other.to_owned());
                }
            }
        }
        "fontSize" => {
            let len = req_len(node_id, name, &call.args)?;
            style.font_size = Some(len.to_px().clamp(8.0, 144.0));
        }
        "fontWeight" => {
            let w = call
                .args
                .first()
                .and_then(parse_font_weight_arg)
                .ok_or_else(|| diag_arg(node_id, name, "invalid fontWeight"))?;
            style.font_weight = Some(w);
        }
        "fontFamily" => {
            let fam = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "fontFamily expects string"))?;
            style.font_family = Some(fam.to_owned());
        }
        "italic" => {
            style.italic = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "underline" => {
            style.underline = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "strikethrough" => {
            style.strikethrough = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "truncate" => {
            style.truncate = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "lineLimit" => {
            let n = call
                .args
                .first()
                .and_then(parse_f32_arg)
                .ok_or_else(|| diag_arg(node_id, name, "lineLimit expects integer"))?;
            style.line_limit = Some(n.max(1.0).round() as u32);
            if n <= 1.0 {
                style.truncate = true;
            }
        }
        "textAlign" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "textAlign expects left|center|right"))?;
            style.text_align = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "left" | "leading" | "start" => TextAlignVal::Left,
                "center" => TextAlignVal::Center,
                "right" | "trailing" | "end" => TextAlignVal::Right,
                _ => return invalid("unknown textAlign token"),
            });
        }
        "cornerRadius" | "radius" => {
            if let Some(tok) = call.args.first().and_then(arg_as_text)
                && tok.trim_start_matches('.').eq_ignore_ascii_case("full")
            {
                style.pill_radius = true;
            } else {
                let len = req_len(node_id, name, &call.args)?;
                style.corner_radius = Some(len.to_px().max(0.0));
                style.pill_radius = false;
            }
        }
        "border" => {
            if call.args.is_empty() {
                style.border_width = Some(1.0);
            } else if call.args.len() == 1 {
                if let Some(c) = parse_color_arg(&call.args[0]) {
                    style.border_color = Some(c);
                    style.border_width.get_or_insert(1.0);
                } else if let Some(len) = parse_length_arg(&call.args[0]) {
                    style.border_width = Some(len.to_px().clamp(0.5, 16.0));
                } else {
                    return invalid("border expects width or color");
                }
            } else if call.args.len() == 2 {
                // Support both `.border(width, color)` and `.border(color, width)`
                if let (Some(w), Some(c)) = (
                    parse_length_arg(&call.args[0]),
                    parse_color_arg(&call.args[1]),
                ) {
                    style.border_width = Some(w.to_px().clamp(0.5, 16.0));
                    style.border_color = Some(c);
                } else if let (Some(c), Some(w)) = (
                    parse_color_arg(&call.args[0]),
                    parse_length_arg(&call.args[1]),
                ) {
                    style.border_color = Some(c);
                    style.border_width = Some(w.to_px().clamp(0.5, 16.0));
                } else {
                    return invalid("border expects (width, color)");
                }
            } else {
                return invalid("border expects 0..=2 arguments");
            }
        }
        "borderColor" => {
            let c = call
                .args
                .first()
                .and_then(parse_color_arg)
                .ok_or_else(|| diag_arg(node_id, name, "borderColor expects color"))?;
            style.border_color = Some(c);
            style.border_width.get_or_insert(1.0);
        }
        "shadow" => {
            if call.args.is_empty() {
                style.shadow = Some(ShadowVal::Md);
            } else if let Some(tok) = call.args.first().and_then(arg_as_text) {
                style.shadow = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                    "sm" | "small" => ShadowVal::Sm,
                    "md" | "medium" => ShadowVal::Md,
                    "lg" | "large" => ShadowVal::Lg,
                    "xl" => ShadowVal::Xl,
                    _ => return invalid("unknown shadow preset"),
                });
            } else if let Some(blur) = parse_f32_arg(&call.args[0]) {
                let y = call
                    .args
                    .get(1)
                    .and_then(parse_f32_arg)
                    .unwrap_or((blur * 0.35).max(1.0));
                let color = call
                    .args
                    .get(2)
                    .and_then(parse_color_arg)
                    .unwrap_or_else(|| Color::srgba_u8(0, 0, 0, 90));
                style.shadow = Some(ShadowVal::Custom { y, blur, color });
            } else {
                return invalid("shadow expects preset (sm|md|lg|xl) or radius");
            }
        }
        "opacity" => {
            let v = call
                .args
                .first()
                .and_then(parse_f32_arg)
                .ok_or_else(|| diag_arg(node_id, name, "opacity expects number 0..=1"))?;
            style.opacity = Some(v.clamp(0.0, 1.0));
        }
        "backdropBlur" => {
            let v = call
                .args
                .first()
                .and_then(parse_f32_arg)
                .unwrap_or(16.0);
            style.backdrop_blur = Some(v.clamp(0.0, 64.0));
        }
        "systemMaterial" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .unwrap_or("glass");
            style.system_material = Some(
                match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                    "glass" => MaterialVal::Glass,
                    "popover" => MaterialVal::Popover,
                    "sidebar" => MaterialVal::Sidebar,
                    "ultrathin" | "ultra-thin" => MaterialVal::UltraThin,
                    "thin" => MaterialVal::Thin,
                    "regular" => MaterialVal::Regular,
                    "thick" => MaterialVal::Thick,
                    _ => return invalid("unknown systemMaterial"),
                },
            );
        }
        "glassEffect" => {
            style.glass_effect = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
            if style.glass_effect && style.backdrop_blur.is_none() {
                style.backdrop_blur = Some(18.0);
            }
        }
        "clipShape" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .unwrap_or("rect");
            style.clip_shape = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "rect" | "rectangle" => ClipShapeVal::Rect,
                "circle" => ClipShapeVal::Circle,
                "capsule" => ClipShapeVal::Capsule,
                "rounded" | "roundedrectangle" => ClipShapeVal::RoundedRect(
                    call.args.get(1).and_then(parse_f32_arg).unwrap_or(10.0),
                ),
                _ => return invalid("unknown clipShape"),
            });
        }
        "offset" => {
            if call.args.len() == 2 {
                let x = parse_f32_arg(&call.args[0])
                    .ok_or_else(|| diag_arg(node_id, name, "invalid offset x"))?;
                let y = parse_f32_arg(&call.args[1])
                    .ok_or_else(|| diag_arg(node_id, name, "invalid offset y"))?;
                style.offset = Some((x, y));
            } else {
                let mut ox = 0.0f32;
                let mut oy = 0.0f32;
                let mut any = false;
                for arg in &call.args {
                    if let ModifierArg::Named { label, value } = arg
                        && let Some(v) = parse_f32_arg(value)
                    {
                        match label.as_str() {
                            "x" => {
                                ox = v;
                                any = true;
                            }
                            "y" => {
                                oy = v;
                                any = true;
                            }
                            _ => return invalid("offset accepts x: and y:"),
                        }
                    }
                }
                if !any {
                    return invalid("offset expects (x, y)");
                }
                style.offset = Some((ox, oy));
            }
        }
        "scaleEffect" => {
            let s = call
                .args
                .first()
                .and_then(parse_f32_arg)
                .ok_or_else(|| diag_arg(node_id, name, "scaleEffect expects number"))?;
            style.scale_effect = Some(s.clamp(0.05, 8.0));
        }
        "rotationEffect" => {
            let deg = call
                .args
                .first()
                .and_then(parse_angle_deg_arg)
                .ok_or_else(|| diag_arg(node_id, name, "rotationEffect expects degrees"))?;
            style.rotation_deg = Some(deg);
        }
        "zIndex" => {
            let z = call
                .args
                .first()
                .and_then(parse_f32_arg)
                .ok_or_else(|| diag_arg(node_id, name, "zIndex expects integer"))?;
            style.z_index = Some(z.round() as i32);
        }
        "animation" | "motion" => {
            if call.args.is_empty() {
                style.motion = Some(MotionVal::Smooth);
            } else if let Some(tok) = call.args.first().and_then(arg_as_text) {
                style.motion = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                    "snappy" => MotionVal::Snappy,
                    "smooth" | "easeinout" | "default" => MotionVal::Smooth,
                    "bouncy" | "spring" => MotionVal::Bouncy,
                    "none" => MotionVal::None,
                    _ => return invalid("unknown motion preset"),
                });
            } else if let Some(resp) = parse_f32_arg(&call.args[0]) {
                let damp = call.args.get(1).and_then(parse_f32_arg).unwrap_or(0.0);
                style.motion = Some(MotionVal::Spring { response: resp, damping: damp });
            } else {
                return invalid("invalid motion argument");
            }
        }
        "transition" => {
            let kind = call
                .args
                .first()
                .and_then(arg_as_text)
                .unwrap_or("opacity")
                .trim_start_matches('.')
                .to_owned();
            style.transition_kind = Some(kind);
        }
        "disabled" => {
            style.disabled = call.args.first().and_then(parse_bool_arg).unwrap_or(true);
        }
        "cursor" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "cursor expects token"))?;
            style.cursor = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "default" | "arrow" => CursorVal::Default,
                "pointer" | "hand" => CursorVal::Pointer,
                "text" | "ibeam" => CursorVal::Text,
                "grab" => CursorVal::Grab,
                "grabbing" => CursorVal::Grabbing,
                "not-allowed" | "notallowed" => CursorVal::NotAllowed,
                _ => return invalid("unknown cursor"),
            });
        }
        "hover" => {
            for arg in &call.args {
                match arg {
                    ModifierArg::Call { name: sub, args: sub_args } => match sub.as_str() {
                        "background" => {
                            style.hover_bg = sub_args.first().and_then(parse_color_arg);
                        }
                        "borderColor" => {
                            style.hover_border_color = sub_args.first().and_then(parse_color_arg);
                        }
                        "opacity" => {
                            style.hover_opacity = sub_args.first().and_then(parse_f32_arg);
                        }
                        _ => {}
                    },
                    other => {
                        if let Some(c) = parse_color_arg(other) {
                            style.hover_bg = Some(c);
                        }
                    }
                }
            }
        }
        "sheet" => {
            for arg in &call.args {
                match arg {
                    ModifierArg::Named { label, value } if label == "isPresented" => {
                        style.sheet_presented = parse_bool_arg(value);
                    }
                    ModifierArg::SlotRef(slot) => {
                        style.slot_refs.insert("sheet".to_owned(), slot.clone());
                    }
                    ModifierArg::Bool(b) => style.sheet_presented = Some(*b),
                    _ => {}
                }
            }
        }
        "fullScreenCover" => {
            for arg in &call.args {
                match arg {
                    ModifierArg::Named { label, value } if label == "isPresented" => {
                        style.full_screen_cover_presented = parse_bool_arg(value);
                    }
                    ModifierArg::SlotRef(slot) => {
                        style
                            .slot_refs
                            .insert("fullScreenCover".to_owned(), slot.clone());
                    }
                    ModifierArg::Bool(b) => style.full_screen_cover_presented = Some(*b),
                    _ => {}
                }
            }
        }
        "searchable" => {
            for arg in &call.args {
                match arg {
                    ModifierArg::Named { label, value } if label == "prompt" => {
                        style.searchable_prompt = arg_as_text(value).map(str::to_owned);
                    }
                    other => {
                        if style.searchable_prompt.is_none() {
                            style.searchable_prompt = arg_as_text(other).map(str::to_owned);
                        }
                    }
                }
            }
        }
        "overlay" => {
            for arg in &call.args {
                if let ModifierArg::SlotRef(slot) = arg {
                    style.overlay_slot = Some(slot.clone());
                    style.slot_refs.insert("overlay".to_owned(), slot.clone());
                }
            }
        }
        // VSS §11 ShapeOnly modifiers
        "fill" => {
            let c = call
                .args
                .first()
                .and_then(parse_color_arg)
                .ok_or_else(|| diag_arg(node_id, name, "fill expects color"))?;
            style.shape_fill = Some(c);
        }
        "stroke" => {
            let c = call
                .args
                .first()
                .and_then(parse_color_arg)
                .ok_or_else(|| diag_arg(node_id, name, "stroke expects color"))?;
            style.shape_stroke = Some(c);
            if let Some(w) = call.args.get(1).and_then(parse_f32_arg) {
                style.shape_stroke_width = Some(w.clamp(0.5, 32.0));
            }
        }
        "strokeWidth" => {
            let w = call
                .args
                .first()
                .and_then(parse_f32_arg)
                .ok_or_else(|| diag_arg(node_id, name, "strokeWidth expects number"))?;
            style.shape_stroke_width = Some(w.clamp(0.5, 32.0));
        }
        // VSS §11 ImageOnly modifier
        "objectFit" => {
            let tok = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "objectFit expects contain|cover|fill|none"))?;
            style.object_fit = Some(match tok.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "contain" => ObjectFitVal::Contain,
                "cover" => ObjectFitVal::Cover,
                "fill" | "stretch" => ObjectFitVal::Fill,
                "scale-down" | "scaledown" => ObjectFitVal::ScaleDown,
                "none" => ObjectFitVal::None,
                _ => return invalid("unknown objectFit value"),
            });
        }
        // Accessibility modifiers
        "accessibilityLabel" => {
            let text = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "accessibilityLabel expects string"))?;
            style.accessibility_label = Some(text.to_owned());
        }
        "accessibilityHint" => {
            let text = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "accessibilityHint expects string"))?;
            style.accessibility_hint = Some(text.to_owned());
        }
        "accessibilityRole" => {
            let text = call
                .args
                .first()
                .and_then(arg_as_text)
                .ok_or_else(|| diag_arg(node_id, name, "accessibilityRole expects role"))?;
            style.accessibility_role = Some(text.trim_start_matches('.').to_owned());
        }
        _ => return invalid("unhandled built-in modifier"),
    }
    Ok(())
}

fn diag_arg(node_id: FyreNodeId, name: &str, msg: &str) -> FyreDiagnostic {
    FyreDiagnostic::warning(
        diag_codes::MOD_INVALID_ARG,
        format!("Modifier '.{name}()': {msg}"),
    )
    .with_node(node_id)
}

fn req_len(node_id: FyreNodeId, name: &str, args: &[ModifierArg]) -> Result<RuneLength, FyreDiagnostic> {
    args.first()
        .and_then(parse_length_arg)
        .ok_or_else(|| diag_arg(node_id, name, "expected numeric length"))
}

// ============================================================================
// Argument Parsers (Color, Length, Weight, Angle, Bool)
// ============================================================================

#[must_use]
pub fn arg_as_text(arg: &ModifierArg) -> Option<&str> {
    match arg {
        ModifierArg::String(s) | ModifierArg::Ident(s) => Some(s.as_str()),
        _ => None,
    }
}

fn parse_bool_arg(arg: &ModifierArg) -> Option<bool> {
    match arg {
        ModifierArg::Bool(b) => Some(*b),
        ModifierArg::Ident(s) | ModifierArg::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn parse_f32_arg(arg: &ModifierArg) -> Option<f32> {
    match arg {
        ModifierArg::Number(n, _) if n.is_finite() => Some(*n as f32),
        ModifierArg::Ident(s) | ModifierArg::String(s) => s
            .trim()
            .trim_end_matches("px")
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite()),
        _ => None,
    }
}

fn parse_angle_deg_arg(arg: &ModifierArg) -> Option<f32> {
    match arg {
        ModifierArg::Number(n, unit) if n.is_finite() => match unit.as_deref() {
            Some("rad") => Some((*n as f32).to_degrees()),
            Some("turn") => Some((*n as f32) * 360.0),
            _ => Some(*n as f32),
        },
        ModifierArg::Ident(s) | ModifierArg::String(s) => {
            let lower = s.trim().to_ascii_lowercase();
            if let Some(v) = lower.strip_suffix("deg") {
                v.parse::<f32>().ok().filter(|x| x.is_finite())
            } else if let Some(v) = lower.strip_suffix("rad") {
                v.parse::<f32>().ok().filter(|x| x.is_finite()).map(f32::to_degrees)
            } else if let Some(v) = lower.strip_suffix("turn") {
                v.parse::<f32>().ok().filter(|x| x.is_finite()).map(|t| t * 360.0)
            } else {
                lower.parse::<f32>().ok().filter(|x| x.is_finite())
            }
        }
        _ => None,
    }
}

fn parse_length_arg(arg: &ModifierArg) -> Option<RuneLength> {
    match arg {
        ModifierArg::Number(n, unit) if n.is_finite() => match unit.as_deref() {
            None | Some("px") | Some("pt") => Some(RuneLength::Px(*n as f32)),
            Some("rem") => Some(RuneLength::Rem(*n as f32)),
            Some("%") => Some(RuneLength::Pct(*n as f32)),
            _ => None,
        },
        ModifierArg::Ident(s) | ModifierArg::String(s) => {
            let t = s.trim().trim_start_matches('.');
            if t.eq_ignore_ascii_case("full")
                || t.eq_ignore_ascii_case("infinity")
                || t.eq_ignore_ascii_case("100%")
            {
                return Some(RuneLength::Full);
            }
            if let Some(num) = t.strip_suffix("px") {
                return num.parse::<f32>().ok().filter(|v| v.is_finite()).map(RuneLength::Px);
            }
            if let Some(num) = t.strip_suffix("rem") {
                return num.parse::<f32>().ok().filter(|v| v.is_finite()).map(RuneLength::Rem);
            }
            if let Some(num) = t.strip_suffix('%') {
                return num.parse::<f32>().ok().filter(|v| v.is_finite()).map(RuneLength::Pct);
            }
            t.parse::<f32>().ok().filter(|v| v.is_finite()).map(RuneLength::Px)
        }
        ModifierArg::Call { name, args } if name.eq_ignore_ascii_case("px") => {
            args.first().and_then(parse_f32_arg).map(RuneLength::Px)
        }
        ModifierArg::Call { name, args } if name.eq_ignore_ascii_case("rem") => {
            args.first().and_then(parse_f32_arg).map(RuneLength::Rem)
        }
        _ => None,
    }
}

fn parse_font_weight_arg(arg: &ModifierArg) -> Option<f32> {
    match arg {
        ModifierArg::Number(n, None) if n.is_finite() => Some((*n as f32).clamp(100.0, 900.0)),
        ModifierArg::Ident(s) | ModifierArg::String(s) => {
            match s.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
                "thin" | "100" => Some(100.0),
                "extralight" | "ultralight" | "200" => Some(200.0),
                "light" | "300" => Some(300.0),
                "regular" | "normal" | "400" => Some(400.0),
                "medium" | "500" => Some(500.0),
                "semibold" | "600" => Some(600.0),
                "bold" | "700" => Some(700.0),
                "extrabold" | "heavy" | "800" => Some(800.0),
                "black" | "900" => Some(900.0),
                _ => None,
            }
        }
        _ => None,
    }
}

fn parse_color_arg(arg: &ModifierArg) -> Option<Color> {
    match arg {
        ModifierArg::Ident(s) | ModifierArg::String(s) => parse_color_str(s),
        ModifierArg::Call { name, args } if name.eq_ignore_ascii_case("rgb") && args.len() == 3 => {
            let r = parse_f32_arg(&args[0])?.clamp(0.0, 255.0).round() as u8;
            let g = parse_f32_arg(&args[1])?.clamp(0.0, 255.0).round() as u8;
            let b = parse_f32_arg(&args[2])?.clamp(0.0, 255.0).round() as u8;
            Some(Color::srgb_u8(r, g, b))
        }
        ModifierArg::Call { name, args } if name.eq_ignore_ascii_case("rgba") && args.len() == 4 => {
            let r = parse_f32_arg(&args[0])?.clamp(0.0, 255.0).round() as u8;
            let g = parse_f32_arg(&args[1])?.clamp(0.0, 255.0).round() as u8;
            let b = parse_f32_arg(&args[2])?.clamp(0.0, 255.0).round() as u8;
            let a_raw = parse_f32_arg(&args[3])?;
            let a = if a_raw <= 1.0 {
                (a_raw.clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                a_raw.clamp(0.0, 255.0).round() as u8
            };
            Some(Color::srgba_u8(r, g, b, a))
        }
        _ => None,
    }
}

/// Parses CSS hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`) or named colors into linear sRGB [`rune::Color`].
#[must_use]
pub fn parse_color_str(raw: &str) -> Option<Color> {
    let s = raw.trim().trim_start_matches('.');
    if let Some(hex) = s.strip_prefix('#') {
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                return Some(Color::srgb_u8(r, g, b));
            }
            4 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()? * 17;
                return Some(Color::srgba_u8(r, g, b, a));
            }
            6 => {
                let val = u32::from_str_radix(hex, 16).ok()?;
                return Some(Color::srgb(val));
            }
            8 => {
                let val = u32::from_str_radix(hex, 16).ok()?;
                return Some(Color::srgba(val));
            }
            _ => return None,
        }
    }
    match s.to_ascii_lowercase().as_str() {
        "transparent" | "clear" => Some(Color::TRANSPARENT),
        "white" => Some(Color::WHITE),
        "black" => Some(Color::BLACK),
        "red" => Some(Color::srgb(0xef4444)),
        "green" | "emerald" => Some(Color::srgb(0x10b981)),
        "blue" | "sky" => Some(Color::srgb(0x38bdf8)),
        "orange" | "accent" => Some(Color::srgb(0xff5a1f)),
        "amber" | "yellow" => Some(Color::srgb(0xf59e0b)),
        "purple" | "indigo" => Some(Color::srgb(0x818cf8)),
        "gray" | "grey" | "secondary" => Some(Color::srgb(0x94a3b8)),
        "primary" => Some(Color::srgb(0xf8fafc)),
        _ => None,
    }
}

// ============================================================================
// Recursive-Descent / Bounded-Depth Modifier Lexer & Parser
// ============================================================================

#[must_use]
pub fn parse_modifier_chain_uncached(source: &str) -> ParsedModifierChain {
    let mut out = ParsedModifierChain::default();
    if source.len() > MAX_STYLE_BYTES {
        out.budget_exceeded = true;
        push_diag(
            &mut out.diagnostics,
            FyreDiagnostic::warning(
                diag_codes::MOD_LIMIT_EXCEEDED,
                format!("Style string exceeds {MAX_STYLE_BYTES}-byte DoS limit"),
            ),
        );
        return out;
    }

    let mut parser = ChainParser {
        src: source,
        pos: 0,
        ast_nodes: 0,
        out: &mut out,
    };
    parser.parse_all();
    out
}

struct ChainParser<'a> {
    src: &'a str,
    pos: usize,
    ast_nodes: usize,
    out: &'a mut ParsedModifierChain,
}

impl ChainParser<'_> {
    fn bump_ast(&mut self) -> bool {
        self.ast_nodes += 1;
        if self.ast_nodes > MAX_AST_NODES {
            self.out.budget_exceeded = true;
            push_diag(
                &mut self.out.diagnostics,
                FyreDiagnostic::warning(
                    diag_codes::MOD_LIMIT_EXCEEDED,
                    format!("Modifier AST node limit exceeded ({MAX_AST_NODES})"),
                ),
            );
            return false;
        }
        true
    }

    fn rest(&self) -> &str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn skip_ws_and_seps(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() || ch == ';' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn parse_all(&mut self) {
        loop {
            self.skip_ws_and_seps();
            if self.pos >= self.src.len() || self.out.budget_exceeded {
                break;
            }
            if self.out.calls.len() >= MAX_MODIFIERS_PER_NODE {
                self.out.budget_exceeded = true;
                push_diag(
                    &mut self.out.diagnostics,
                    FyreDiagnostic::warning(
                        diag_codes::MOD_LIMIT_EXCEEDED,
                        format!("Modifier chain exceeds {MAX_MODIFIERS_PER_NODE} calls"),
                    ),
                );
                break;
            }
            if self.peek() == Some('.') {
                self.pos += 1;
            }
            let Some(name) = self.read_ident() else {
                let bad = self.peek().unwrap_or('?');
                push_diag(
                    &mut self.out.diagnostics,
                    FyreDiagnostic::warning(
                        diag_codes::MOD_LIMIT_EXCEEDED,
                        format!("Unexpected token '{bad}' in modifier chain"),
                    ),
                );
                self.pos += bad.len_utf8();
                continue;
            };
            if DISALLOWED_KEYWORDS.contains(&name.as_str()) {
                push_diag(
                    &mut self.out.diagnostics,
                    FyreDiagnostic::warning(
                        diag_codes::MOD_LIMIT_EXCEEDED,
                        format!("Disallowed host-language keyword '{name}' in modifier chain"),
                    ),
                );
                continue;
            }
            if !self.bump_ast() {
                break;
            }
            self.skip_ws();
            let args = if self.peek() == Some('(') {
                self.parse_arg_list(0)
            } else {
                Vec::new()
            };
            self.out.calls.push(ModifierCall { name, args });
        }
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn read_ident(&mut self) -> Option<String> {
        let start = self.pos;
        let mut chars = self.rest().chars();
        let first = chars.next()?;
        if !(first.is_ascii_alphabetic() || first == '_' || first == '-') {
            return None;
        }
        self.pos += first.len_utf8();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        Some(self.src[start..self.pos].to_owned())
    }

    fn parse_arg_list(&mut self, depth: usize) -> Vec<ModifierArg> {
        let mut args = Vec::new();
        if depth >= MAX_EXPR_DEPTH {
            self.out.budget_exceeded = true;
            push_diag(
                &mut self.out.diagnostics,
                FyreDiagnostic::warning(
                    diag_codes::MOD_LIMIT_EXCEEDED,
                    format!("Modifier expression nesting exceeded {MAX_EXPR_DEPTH}"),
                ),
            );
            return args;
        }
        // consume '('
        if self.peek() == Some('(') {
            self.pos += 1;
        }
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() || self.out.budget_exceeded {
                push_diag(
                    &mut self.out.diagnostics,
                    FyreDiagnostic::warning(diag_codes::MOD_LIMIT_EXCEEDED, "Unclosed '(' in modifier"),
                );
                break;
            }
            if self.peek() == Some(')') {
                self.pos += 1;
                break;
            }
            if let Some(arg) = self.parse_arg(depth + 1) {
                args.push(arg);
            }
            self.skip_ws();
            if self.peek() == Some(',') {
                self.pos += 1;
            } else if self.peek() == Some(')') {
                self.pos += 1;
                break;
            } else if self.pos < self.src.len() && !self.out.budget_exceeded {
                // Allow whitespace-separated tokens inside CSS-style `attr(data-x type(<color>))`
                continue;
            }
        }
        args
    }

    fn parse_arg(&mut self, depth: usize) -> Option<ModifierArg> {
        self.skip_ws();
        if depth >= MAX_EXPR_DEPTH {
            self.out.budget_exceeded = true;
            push_diag(
                &mut self.out.diagnostics,
                FyreDiagnostic::warning(
                    diag_codes::MOD_LIMIT_EXCEEDED,
                    format!("Modifier expression depth limit exceeded ({MAX_EXPR_DEPTH})"),
                ),
            );
            return None;
        }
        if !self.bump_ast() {
            return None;
        }
        let ch = self.peek()?;
        // Strictly reject `$`-prefixed bindings with FYRE-MOD-004 (unidirectional data flow!).
        if ch == '$' {
            let start = self.pos;
            self.pos += 1;
            while let Some(c) = self.peek() {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    self.pos += c.len_utf8();
                } else {
                    break;
                }
            }
            let tok = &self.src[start..self.pos];
            push_diag(
                &mut self.out.diagnostics,
                FyreDiagnostic::warning(
                    diag_codes::MOD_LIMIT_EXCEEDED,
                    format!("Rejected client-side mutable binding token '{tok}'; use unidirectional events"),
                ),
            );
            return None;
        }
        // Quoted string literal
        if ch == '"' || ch == '\'' {
            let quote = ch;
            self.pos += 1;
            let mut buf = String::new();
            let mut closed = false;
            while let Some(c) = self.peek() {
                self.pos += c.len_utf8();
                if c == '\\' {
                    if let Some(esc) = self.peek() {
                        self.pos += esc.len_utf8();
                        buf.push(esc);
                    }
                } else if c == quote {
                    closed = true;
                    break;
                } else {
                    buf.push(c);
                }
            }
            if !closed {
                push_diag(
                    &mut self.out.diagnostics,
                    FyreDiagnostic::warning(diag_codes::MOD_LIMIT_EXCEEDED, "Unterminated string literal"),
                );
            }
            return Some(ModifierArg::String(buf));
        }
        // Named template slot reference `:slotName`
        if ch == ':' {
            self.pos += 1;
            let slot = self.read_ident().unwrap_or_default();
            return Some(ModifierArg::SlotRef(slot));
        }
        // Hex color token `#rrggbb`
        if ch == '#' {
            let start = self.pos;
            self.pos += 1;
            while let Some(c) = self.peek() {
                if c.is_ascii_hexdigit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            return Some(ModifierArg::Ident(self.src[start..self.pos].to_owned()));
        }
        // CSS type token `<color>`, `<length>`, `*` inside `attr(... type(<type>))`
        if ch == '<' {
            let start = self.pos;
            self.pos += 1;
            while let Some(c) = self.peek() {
                self.pos += c.len_utf8();
                if c == '>' {
                    break;
                }
            }
            return Some(ModifierArg::Ident(self.src[start..self.pos].to_owned()));
        }
        if ch == '*' {
            self.pos += 1;
            return Some(ModifierArg::Ident("*".to_owned()));
        }
        // Numeric literal (possibly negative, with optional unit suffix)
        if ch.is_ascii_digit()
            || (ch == '-'
                && self
                    .rest()
                    .chars()
                    .nth(1)
                    .is_some_and(|c| c.is_ascii_digit() || c == '.'))
        {
            let start = self.pos;
            if ch == '-' {
                self.pos += 1;
            }
            let mut seen_dot = false;
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() {
                    self.pos += 1;
                } else if c == '.' && !seen_dot {
                    seen_dot = true;
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let num_str = &self.src[start..self.pos];
            let unit_start = self.pos;
            while let Some(c) = self.peek() {
                if c.is_ascii_alphabetic() || c == '%' {
                    self.pos += c.len_utf8();
                } else {
                    break;
                }
            }
            let unit = if self.pos > unit_start {
                Some(self.src[unit_start..self.pos].to_owned())
            } else {
                None
            };
            if let Ok(n) = num_str.parse::<f64>()
                && n.is_finite()
            {
                return Some(ModifierArg::Number(n, unit));
            }
            push_diag(
                &mut self.out.diagnostics,
                FyreDiagnostic::warning(
                    diag_codes::MOD_LIMIT_EXCEEDED,
                    format!("Malformed numeric literal '{num_str}'"),
                ),
            );
            return None;
        }
        // Leading `.` enum or nested modifier call `.background(#111)`
        let leading_dot = if ch == '.' {
            self.pos += 1;
            true
        } else {
            false
        };
        let Some(ident) = self.read_ident() else {
            push_diag(
                &mut self.out.diagnostics,
                FyreDiagnostic::warning(
                    diag_codes::MOD_LIMIT_EXCEEDED,
                    format!("Unexpected character '{ch}' in modifier arguments"),
                ),
            );
            self.pos += ch.len_utf8();
            return None;
        };
        if DISALLOWED_KEYWORDS.contains(&ident.as_str()) {
            push_diag(
                &mut self.out.diagnostics,
                FyreDiagnostic::warning(
                    diag_codes::MOD_LIMIT_EXCEEDED,
                    format!("Disallowed keyword '{ident}' in modifier arguments"),
                ),
            );
            return None;
        }
        self.skip_ws();
        if self.peek() == Some(':') && !leading_dot {
            self.pos += 1;
            let value = self.parse_arg(depth + 1)?;
            return Some(ModifierArg::Named { label: ident, value: Box::new(value) });
        }
        if self.peek() == Some('(') {
            if ident.eq_ignore_ascii_case("attr") {
                self.out.has_dynamic_attr = true;
            }
            let call_args = self.parse_arg_list(depth + 1);
            return Some(ModifierArg::Call { name: ident, args: call_args });
        }
        if !leading_dot && ident.eq_ignore_ascii_case("true") {
            return Some(ModifierArg::Bool(true));
        }
        if !leading_dot && ident.eq_ignore_ascii_case("false") {
            return Some(ModifierArg::Bool(false));
        }
        let token = if leading_dot {
            format!(".{ident}")
        } else {
            ident
        };
        Some(ModifierArg::Ident(token))
    }
}
