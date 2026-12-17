//! Canonical VML 2.1.0 (`<!doctype rune+vml>`) fixtures for all 16 Fyre Rune showcase routes
//! plus navigation detail / modal sub-routes (`SPEC.md` §12.2).

use fyre_bridge::FyreClientProfile;

/// Mutable interactive state reflected in live showcase routes.
#[derive(Debug, Clone)]
pub struct ShowcaseState {
    pub counter: i64,
    pub last_action: String,
    pub name_input: String,
    pub password_input: String,
    pub notes_input: String,
    pub toggle_metal_sync: bool,
    pub checkbox_diagnostics: bool,
    pub switch_gpu_vsync: bool,
    pub radio_quality: String,
    pub slider_blur: f64,
    pub stepper_columns: i64,
    pub picker_backend: String,
    pub accent_color: String,
    pub progress_value: f64,
    pub active_tab: usize,
    pub disclosure_expanded: bool,
    pub animation_expanded: bool,
    pub bench_last_us: f64,
    pub bench_ops_applied: usize,
    pub bench_cell_ticks: [usize; 8],
    pub dialog_status: String,
    pub lifecycle_status: String,
}

impl Default for ShowcaseState {
    fn default() -> Self {
        Self {
            counter: 0,
            last_action: "Ready — click any control to dispatch a unidirectional Rune event".to_owned(),
            name_input: "Ada Lovelace".to_owned(),
            password_input: "fyre-token-2026".to_owned(),
            notes_input: "GPU-accelerated Rune El tree driven by Crane / crane-mock v0.3.0.".to_owned(),
            toggle_metal_sync: true,
            checkbox_diagnostics: true,
            switch_gpu_vsync: true,
            radio_quality: "ultra".to_owned(),
            slider_blur: 0.65,
            stepper_columns: 3,
            picker_backend: "Metal".to_owned(),
            accent_color: "#ff5a1f".to_owned(),
            progress_value: 0.72,
            active_tab: 0,
            disclosure_expanded: true,
            animation_expanded: false,
            bench_last_us: 0.0,
            bench_ops_applied: 0,
            bench_cell_ticks: [0; 8],
            dialog_status: "No dialog answered yet.".to_owned(),
            lifecycle_status: "Online · Tier 1 <head> templates registered".to_owned(),
        }
    }
}

impl ShowcaseState {
    #[must_use]
    pub fn form_summary(&self) -> String {
        format!(
            "Diag: {} · Sync: {} · VSync: {} · Quality: {} · Blur: {}% · Cols: {} · GPU: {} · Accent: {}",
            if self.checkbox_diagnostics { "on" } else { "off" },
            if self.toggle_metal_sync { "on" } else { "off" },
            if self.switch_gpu_vsync { "on" } else { "off" },
            self.radio_quality,
            (self.slider_blur * 100.0).round() as i64,
            self.stepper_columns,
            self.picker_backend,
            self.accent_color,
        )
    }
}

fn esc_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn doc(title: &str, extra_head: &str, body: &str) -> String {
    let title_esc = esc_xml(title);
    format!(
        r#"<!doctype rune+vml>
<vml>
  <head>
    <title>{title_esc}</title>
    <link rel="stylesheet" href="/styles/rune.vss" type="text/rune+vss" />
{extra_head}
  </head>
  <body>
    <ScrollView class="page">
{body}
    </ScrollView>
  </body>
</vml>
"#
    )
}

/// Route 1: `/counter` — Incremental `RenderOp` counter + architecture overview.
#[must_use]
pub fn route_counter(state: &ShowcaseState) -> String {
    let count = state.counter;
    let action = esc_xml(&state.last_action);
    doc(
        "Counter & Overview",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <HStack style=".items(center) .justify(between) .width(full) .gap(8) .flexWrap(true)">
          <Heading level="1" class="hero-title">Fyre Rune Native Client</Heading>
          <Badge class="hero-badge">text/rune+vml · Metal</Badge>
        </HStack>
        <Text class="muted">Zero-DOM GPU-accelerated Rune El trees with analytic springs, Taffy layout, crane-mock v0.3.0, and VSS 1.1.0.</Text>
      </VStack>

      <Card style=".padding(20) .gap(14)">
        <Heading level="2">Interactive Counter (Incremental RenderOp Diffs)</Heading>
        <HStack style=".items(center) .gap(16) .flexWrap(true)">
          <Text id="counter-value" style=".fontSize(36) .fontWeight(bold) .foregroundStyle(var(--accent-brand))">{count}</Text>
          <Text id="counter-caption" class="muted">Updated via atomic SetText + SetAttribute commits without re-mounting the tree.</Text>
        </HStack>
        <HStack style=".gap(10) .flexWrap(true)">
          <Button id="btn-dec" variant="secondary">- Decrement</Button>
          <Button id="btn-inc" variant="primary">+ Increment</Button>
          <Button id="btn-inc10" variant="secondary">+10 Burst</Button>
          <Button id="btn-reset" variant="destructive">Reset</Button>
        </HStack>
        <Text id="counter-status" class="muted">{action}</Text>
      </Card>

      <Grid columns="3" style=".gap(12)">
        <VStack class="metric-card">
          <Text class="muted">Layer 1 · fyre-bridge v0.3.0</Text>
          <Heading level="3">0 External Crates</Heading>
          <Text class="muted">FYRE_WIRE_V1 codec + libcrane_mock.a C ABI + GeometrySnapshot.</Text>
        </VStack>
        <VStack class="metric-card">
          <Text class="muted">Layer 2 · fyre-rune</Text>
          <Heading level="3">81 Rune Elements</Heading>
          <Text class="muted">Iterative El renderer + virtual_rows + Springs + VSS 1.1.0.</Text>
        </VStack>
        <VStack class="metric-card">
          <Text class="muted">Layer 3 · Privacy Isolation</Text>
          <Heading level="3">Opt-In Only</Heading>
          <Text class="muted">Geolocation, Motion &amp; rune-notify live in separate crates.</Text>
        </VStack>
      </Grid>"#
        ),
    )
}

/// Route 2: `/desktop-native` — Live RFC 9110 `Accept` content negotiation (macOS/Linux/Windows/iOS/Android).
#[must_use]
pub fn route_desktop_native(profile: &FyreClientProfile, accept_header: &str) -> String {
    let accept_escaped = esc_xml(accept_header);
    let gpu = esc_xml(profile.gpu.map_or("metal", |g| g.as_str()));
    let target = esc_xml(profile.target.as_str());
    let os = esc_xml(&profile.os);
    let scheme = profile.color_scheme.as_str();
    let contrast = profile.contrast.as_str();
    let locale = esc_xml(&profile.locale);
    let scale = format!("{:.2}x", profile.scale);
    let hz = format!("{} Hz", profile.refresh_rate.unwrap_or(60));
    let vp = format!("{} × {}", profile.width, profile.height);
    let rm = if profile.reduced_motion { "true" } else { "false" };

    doc(
        "Desktop Native (RFC 9110 Accept)",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <HStack style=".items(center) .justify(between) .width(full) .gap(8) .flexWrap(true)">
          <Heading level="1" class="hero-title">Desktop &amp; Target Content Negotiation</Heading>
          <Badge class="hero-badge">GPU: {gpu}</Badge>
        </HStack>
        <Text class="muted">Dynamic route generated live from the RFC 9110 Accept header negotiated with crane-mock.</Text>
      </VStack>

      <Card style=".padding(16) .gap(10)">
        <Heading level="2">Live Negotiated Accept Header</Heading>
        <Box style=".padding(12) .background(var(--surface-elevated)) .cornerRadius(8) .border(1, var(--border-subtle))">
          <Text id="accept-header-value" style=".font(mono) .fontSize(12) .foregroundStyle(var(--accent-code))">{accept_escaped}</Text>
        </Box>
      </Card>

      <Grid columns="2" style=".gap(10)">
        <VStack class="metric-card">
          <Text class="muted">Target / OS</Text>
          <Heading level="3">{target} · {os}</Heading>
        </VStack>
        <VStack class="metric-card">
          <Text class="muted">GPU Backend</Text>
          <Heading level="3">{gpu}</Heading>
        </VStack>
        <VStack class="metric-card">
          <Text class="muted">Display Scale &amp; Refresh</Text>
          <Heading level="3">{scale} @ {hz}</Heading>
        </VStack>
        <VStack class="metric-card">
          <Text class="muted">Viewport &amp; Theme</Text>
          <Heading level="3">{vp} · {scheme}</Heading>
        </VStack>
      </Grid>

      <Card style=".padding(16) .gap(10)">
        <Heading level="2">Switch Target Profile Live</Heading>
        <Text class="muted">Contrast: {contrast} · Reduced Motion: {rm} · Locale: {locale}</Text>
        <HStack style=".gap(8) .flexWrap(true)">
          <Button id="preset-metal" variant="primary">macOS Metal</Button>
          <Button id="preset-vulkan" variant="secondary">Linux Vulkan</Button>
          <Button id="preset-dx12" variant="secondary">Windows DX12</Button>
          <Button id="preset-ios" variant="secondary">iOS Touch</Button>
          <Button id="preset-android" variant="secondary">Android Touch</Button>
          <Button id="preset-toggle-theme" variant="secondary">Toggle Theme</Button>
        </HStack>
      </Card>"#
        ),
    )
}

/// Route 3: `/vss` — Authentic VSS 1.1.0 cascade (`rune.vss`, `@import tokens.vss`, inline `<style>`, `@layer`, `@supports`, `var()`, `attr()`, `reset;`).
#[must_use]
pub fn route_vss() -> String {
    let inline_style = r#"    <style type="text/rune+vss">
      @layer utilities {
        .inline-accent-pill {
          .background(#059669);
          .foregroundStyle(#ffffff);
          .px(10);
          .py(4);
          .cornerRadius(full);
        }
      }
    </style>"#;

    doc(
        "View Style Sheets (VSS 1.1.0)",
        inline_style,
        r##"      <VStack class="hero-card media-scheme-card">
        <HStack style=".items(center) .justify(between) .width(full) .gap(8) .flexWrap(true)">
          <Heading level="1" class="hero-title">View Style Sheets (VSS 1.1.0)</Heading>
          <Badge class="inline-accent-pill">@layer utilities</Badge>
        </HStack>
        <Text class="muted">Loaded from /styles/rune.vss (text/rune+vss) + @import /styles/tokens.vss (text/vss) + inline &lt;style&gt;.</Text>
      </VStack>

      <Grid columns="2" style=".gap(12)">
        <VStack class="supports-probe-box">
          <Heading level="3">@supports (shadow(md)) Probe</Heading>
          <Text class="muted">Evaluated live via lock-free SignatureProbe: shadow(md) matches; unknown future modifiers are ignored cleanly.</Text>
        </VStack>

        <VStack class="vss-attr-demo" data-accent="#38bdf8">
          <Heading level="3">Typed attr(data-accent type(&lt;color&gt;))</Heading>
          <Text class="muted">One-way downward attribute read across all 10 canonical CSS types with fallback token.</Text>
        </VStack>

        <VStack class="vss-reset-demo">
          <Heading level="3">VSS reset; Cascade Escape Hatch</Heading>
          <Text class="muted">Earlier red fill and 24px padding cleared cleanly by reset; before emerald border styles apply.</Text>
        </VStack>

        <VStack class="metric-card">
          <Heading level="3">Nested &amp; Selectors &amp; Design Tokens</Heading>
          <Text class="muted">Shared var(--surface-card), var(--accent-brand), and @media (prefers-color-scheme) stay in sync.</Text>
        </VStack>
      </Grid>

      <Card style=".padding(16) .gap(10)">
        <Heading level="2">Native Rune Materials &amp; Layer Effects</Heading>
        <Grid columns="2" style=".gap(12)">
          <VStack style=".padding(14) .cornerRadius(10) .background(var(--surface-elevated)) .border(1, var(--border-subtle)) .shadow(sm)">
            <Heading level="4">Shadow SM · Elevation 1</Heading>
            <Text class="muted">Subtle surface lift with continuous superellipse corners.</Text>
          </VStack>
          <VStack style=".padding(14) .cornerRadius(10) .background(var(--surface-elevated)) .border(1, var(--accent-brand)) .shadow(lg)">
            <Heading level="4">Shadow LG · Accent Focus</Heading>
            <Text class="muted">Linear-light GPU blending with WCAG AA contrast tokens.</Text>
          </VStack>
        </Grid>
      </Card>"##,
    )
}

/// Route 4: `/typography` — Heading hierarchy, font weights, alignment, truncation, monospace & Markdown.
#[must_use]
pub fn route_typography() -> String {
    doc(
        "Typography & Fonts",
        "",
        r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Typography, Monospace &amp; Markdown</Heading>
        <Text class="muted">GPU-rasterized Windfoil/Parley text runs via Rune with Heading H1–H4, Label, Code, Markdown, and binary FontFace registration.</Text>
      </VStack>

      <Card style=".padding(16) .gap(10)">
        <Heading level="1">Heading Level 1 — 24px Bold</Heading>
        <Heading level="2">Heading Level 2 — 18px Semibold</Heading>
        <Heading level="3">Heading Level 3 — 15px Semibold</Heading>
        <Heading level="4">Heading Level 4 — 14px Medium</Heading>
        <Divider />
        <Text style=".fontWeight(light)">Light (300) · Crisp Metal subpixel antialiasing</Text>
        <Text style=".fontWeight(normal)">Regular (400) · Primary body copy</Text>
        <Text style=".fontWeight(medium)">Medium (500) · Emphasized interface labels</Text>
        <Text style=".fontWeight(bold)">Bold (700) · Key numerical readouts</Text>
        <Text style=".italic()">Italic typographic emphasis</Text>
        <Code>fn render_rune(store: &amp;FyreNodeStore) -&gt; rune::El</Code>
        <Markdown source="**Rune-Kit Markdown**: Supports *italic*, `inline code`, and native syntax highlighting." />
        <HStack style=".gap(12) .items(center) .flexWrap(true)">
          <Label icon="⚡">Icon-prefixed Label</Label>
          <Label icon="🎨">Color-token Label</Label>
          <Badge>SFNT / TTF / OTF Registry</Badge>
        </HStack>
      </Card>"#,
    )
}

/// Route 5: `/buttons` — Button variants, links, hover/focus, and disabled state suppression.
#[must_use]
pub fn route_buttons(state: &ShowcaseState) -> String {
    let action = esc_xml(&state.last_action);
    doc(
        "Buttons & Actions",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Buttons, Links &amp; Action States</Heading>
        <Text class="muted">Native Rune on_press, hover_fill, Cursor::Pointer, keyboard focus, and disabled suppression.</Text>
      </VStack>

      <Card style=".padding(16) .gap(12)">
        <Heading level="2">Interactive Variants</Heading>
        <HStack style=".gap(10) .items(center) .flexWrap(true)">
          <Button id="btn-primary-demo" variant="primary">Primary Action</Button>
          <Button id="btn-secondary-demo" variant="secondary">Secondary</Button>
          <Button id="btn-ghost-demo" variant="ghost">Ghost</Button>
          <Button id="btn-destructive-demo" variant="destructive">Destructive</Button>
          <Button id="btn-disabled-demo" variant="primary" disabled="true">Disabled (Suppressed)</Button>
        </HStack>
        <Divider />
        <HStack style=".gap(16) .items(center) .flexWrap(true)">
          <Link id="link-to-vss" href="/vss">PascalCase &lt;Link&gt; to /vss</Link>
          <NavigationLink id="navlink-to-nav" destination="/navigation">NavigationLink → /navigation</NavigationLink>
        </HStack>
        <Text id="button-last-action" class="muted">{action}</Text>
      </Card>"#
        ),
    )
}

/// Route 6: `/forms` — Unidirectional TextField, SecureField, TextEditor, Checkbox, Toggle, Switch, Radio, Slider, Stepper, Picker, SegmentedControl, ColorPicker.
#[must_use]
pub fn route_forms(state: &ShowcaseState) -> String {
    let name = esc_xml(&state.name_input);
    let pwd = esc_xml(&state.password_input);
    let notes = esc_xml(&state.notes_input);
    let blur_pct = (state.slider_blur * 100.0).round() as i64;
    let picker = esc_xml(&state.picker_backend);
    let radio = esc_xml(&state.radio_quality);
    let accent = esc_xml(&state.accent_color);
    let summary = esc_xml(&state.form_summary());
    doc(
        "Forms & Controls",
        "",
        &format!(
            r##"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Forms &amp; Unidirectional Native Controls</Heading>
        <Text class="muted">Dispatches strict unidirectional EditControl (monotonic edit_revision + UTF-16 selection) upward to crane-mock.</Text>
      </VStack>

      <Form style=".gap(14) .padding(18) .background(var(--surface-card)) .cornerRadius(12) .border(1, var(--border-subtle))">
        <Grid columns="2" style=".gap(14)">
          <Field label="Display Name (TextField)">
            <TextField id="form-name" value="{name}" placeholder="Enter your name" aria-label="Display Name" />
          </Field>
          <Field label="API Token (SecureField)">
            <SecureField id="form-secret" value="{pwd}" placeholder="Secret token" aria-label="API Token" />
          </Field>
        </Grid>

        <Field label="Notes (Multi-line TextEditor)">
          <TextEditor id="form-notes" value="{notes}" placeholder="Write multi-line notes" aria-label="Notes" />
        </Field>

        <Divider />

        <HStack style=".gap(20) .items(center) .flexWrap(true)">
          <Checkbox id="form-checkbox" checked="{cb}">Enable GPU Diagnostics</Checkbox>
          <Toggle id="form-toggle" checked="{tg}">Metal Frame Pacing</Toggle>
          <Switch id="form-switch" checked="{sw}">VSync Lock</Switch>
        </HStack>

        <HStack style=".gap(16) .items(center) .flexWrap(true)">
          <Radio id="form-radio-high" name="quality" value="high" checked="{rh}">Quality: High</Radio>
          <Radio id="form-radio-ultra" name="quality" value="ultra" checked="{ru}">Quality: Ultra</Radio>
          <Text id="form-radio-status" class="muted">Active quality: {radio}</Text>
        </HStack>

        <Divider />

        <Grid columns="2" style=".gap(14)">
          <Field id="form-slider-field" label="Surface Blur ({blur_pct}%)">
            <Slider id="form-slider" value="{slider:.2}" min="0" max="1" step="0.05" />
          </Field>
          <Field id="form-stepper-field" label="Grid Columns ({step})">
            <Stepper id="form-stepper" value="{step}" min="1" max="8" step="1" />
          </Field>
          <Field id="form-picker-field" label="Preferred GPU ({picker})">
            <SegmentedControl id="form-picker" value="{picker}" options="Metal,Vulkan,DX12" />
          </Field>
          <Field id="form-color-field" label="Accent Swatch ({accent})">
            <ColorPicker id="form-color" value="{accent}" />
          </Field>
        </Grid>

        <Divider />

        <HStack style=".gap(12) .items(center) .justify(between) .width(full) .flexWrap(true)">
          <Text id="form-live-summary" class="muted">{summary}</Text>
          <Badge id="form-accent-badge" style=".background({accent}) .foregroundStyle(#ffffff)">Accent: {accent}</Badge>
        </HStack>
      </Form>"##,
            cb = state.checkbox_diagnostics,
            tg = state.toggle_metal_sync,
            sw = state.switch_gpu_vsync,
            rh = state.radio_quality == "high",
            ru = state.radio_quality == "ultra",
            slider = state.slider_blur,
            step = state.stepper_columns,
        ),
    )
}

/// Route 7: `/indicators` — ProgressView, Gauge, Spinner, Badge, Tooltip, ContentUnavailableView & ARIA live.
#[must_use]
pub fn route_indicators(state: &ShowcaseState) -> String {
    let pct = (state.progress_value * 100.0).round() as i64;
    doc(
        "Indicators & Feedback",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Indicators, Status &amp; ARIA Live Feedback</Heading>
        <Text class="muted">Determinate progress bars, gauges, spinners, badges, tooltips, and empty states.</Text>
      </VStack>

      <Card style=".padding(16) .gap(12)">
        <HStack style=".items(center) .justify(between) .width(full) .gap(10) .flexWrap(true)">
          <Heading id="indicator-heading" level="2">Shader Pipeline Warmup ({pct}%)</Heading>
          <HStack style=".gap(8) .flexWrap(true)">
            <Button id="btn-progress-step" variant="primary">+10% Progress</Button>
            <Button id="btn-progress-reset" variant="secondary">Reset</Button>
          </HStack>
        </HStack>
        <ProgressView id="indicator-progress" value="{val:.2}" max="1.0" aria-valuenow="{pct}" aria-valuemin="0" aria-valuemax="100" />
        <HStack style=".gap(16) .items(center) .flexWrap(true)">
          <Gauge id="indicator-gauge" value="{val:.2}" min="0" max="1" label="GPU Utilization" />
          <Spinner label="Syncing Wire Commit" />
          <Badge variant="success">Healthy</Badge>
          <Tooltip content="Announced politely to assistive technologies">
            <Text id="indicator-live-status" role="status" aria-live="polite" class="muted">Live status: {pct}% compiled</Text>
          </Tooltip>
        </HStack>
      </Card>

      <ContentUnavailableView title="No Pending Alerts" description="All 16 showcase views report healthy GPU frame timing." />"#,
            val = state.progress_value,
        ),
    )
}

/// Route 8: `/layout` — VStack, HStack, ZStack, Grid, Card, GroupBox, Section, Spacer, Divider, SplitView.
#[must_use]
pub fn route_layout() -> String {
    doc(
        "Layout & Grids",
        "",
        r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Composable Rune Taffy Layout Primitives</Heading>
        <Text class="muted">Flexbox VStack/HStack, layered ZStack, multi-column Grid, SplitView, Card, GroupBox, Section, Spacer, and Divider.</Text>
      </VStack>

      <GroupBox title="HStack with Spacer">
        <HStack style=".items(center) .width(full) .padding(8) .gap(8)">
          <Badge>Leading</Badge>
          <Spacer />
          <Text class="muted">Centered gap pushed cleanly by &lt;Spacer /&gt;</Text>
          <Spacer />
          <Badge>Trailing</Badge>
        </HStack>
      </GroupBox>

      <Section title="3-Column Responsive Grid">
        <Grid columns="3" style=".gap(10)">
          <Card style=".padding(12)"><Heading level="4">Cell A</Heading><Text class="muted">1fr column</Text></Card>
          <Card style=".padding(12)"><Heading level="4">Cell B</Heading><Text class="muted">Border + radius</Text></Card>
          <Card style=".padding(12)"><Heading level="4">Cell C</Heading><Text class="muted">Shadow preset</Text></Card>
        </Grid>
      </Section>

      <Section title="ZStack Layered Overlay">
        <ZStack style=".height(104) .width(full) .cornerRadius(10) .background(var(--surface-elevated)) .border(1, var(--border-subtle))">
          <Box style=".width(full) .padding(14)">
            <Text class="muted">Base ZStack layer cleanly separated from the overlay badge</Text>
          </Box>
          <Badge variant="accent">Top ZStack Badge</Badge>
        </ZStack>
      </Section>"#,
    )
}

/// Route 9: `/collections` — Virtualized List (`El::virtual_rows`), Table, TabView, DisclosureGroup.
#[must_use]
pub fn route_collections(state: &ShowcaseState) -> String {
    let tab = state.active_tab;
    let expanded = state.disclosure_expanded;
    let mut rows = String::new();
    for i in 1..=24 {
        rows.push_str(&format!(
            r#"            <HStack style=".items(center) .justify(between) .px(12) .py(8) .background(var(--surface-elevated)) .border(1, var(--border-subtle)) .cornerRadius(6) .width(full)"><Text>Virtualized Row {i:02} · Rune El::virtual_rows</Text><Badge>O(visible)</Badge></HStack>
"#
        ));
    }
    doc(
        "Lists, Tables & Collections",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Collections, Virtualized List &amp; Tables</Heading>
        <Text class="muted">Uses Rune El::virtual_rows() for O(visible) scrolling plus structured Table, TabView, and DisclosureGroup.</Text>
      </VStack>

      <TabView id="collections-tabs" value="{tab}" selected="{tab}">
        <Tab value="0" title="Table &amp; Disclosure">
          <VStack style=".gap(12) .padding(12)">
            <Table>
              <TableColumn title="Element" />
              <TableColumn title="Rune Primitive" />
              <TableColumn title="Status" />
              <TableRow><Text>List / LazyVStack</Text><Text>El::virtual_rows</Text><Badge variant="success">Virtualized</Badge></TableRow>
              <TableRow><Text>Canvas / Chart</Text><Text>rune::canvas(Shape)</Text><Badge>GPU Vector</Badge></TableRow>
              <TableRow><Text>Svg / Image</Text><Text>rune::ImageCache</Text><Badge>Polychrome</Badge></TableRow>
            </Table>

            <DisclosureGroup id="collections-disclosure" title="Architecture Notes (Click to toggle)" isExpanded="{expanded}" expanded="{expanded}">
              <Text class="muted">All Table columns enforce the 16-column guardrail (FYRE-VIEW-002) and preserve deterministic layout.</Text>
            </DisclosureGroup>
          </VStack>
        </Tab>
        <Tab value="1" title="Virtualized List (24 rich rows)">
          <List id="collections-vlist" rowHeight="44" style=".height(260) .padding(6)">
{rows}          </List>
        </Tab>
      </TabView>"#
        ),
    )
}

/// Route 10: `/graphics` — Canvas, Chart, Shapes (Rectangle, RoundedRectangle, Circle, Capsule, Ellipse, Path) & VSS §11 fill/stroke.
#[must_use]
pub fn route_graphics() -> String {
    doc(
        "Graphics, Shapes & Canvas",
        "",
        r##"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">GPU Graphics, Shapes, Charts &amp; Canvas</Heading>
        <Text class="muted">Vector primitives painted via rune::Shape / Path uber-shaders and shape-context modifiers (.fill / .stroke) partitioned by VSS §11.</Text>
      </VStack>

      <Card style=".padding(16) .gap(14)">
        <Heading level="2">Vector Shape Primitives</Heading>
        <HStack style=".gap(16) .items(end) .flexWrap(true)">
          <VStack style=".items(center) .gap(6)">
            <Rectangle style=".fill(#ff5a1f) .stroke(#f8fafc) .strokeWidth(2) .size(72, 48)" />
            <Text class="muted">Rectangle</Text>
          </VStack>
          <VStack style=".items(center) .gap(6)">
            <RoundedRectangle style=".fill(#38bdf8) .stroke(#0ea5e9) .strokeWidth(2) .size(72, 48) .cornerRadius(12)" />
            <Text class="muted">RoundedRect</Text>
          </VStack>
          <VStack style=".items(center) .gap(6)">
            <Circle style=".fill(#10b981) .stroke(#34d399) .strokeWidth(3) .size(54, 54)" />
            <Text class="muted">Circle</Text>
          </VStack>
          <VStack style=".items(center) .gap(6)">
            <Capsule style=".fill(#f59e0b) .stroke(#fbbf24) .strokeWidth(2) .size(92, 40)" />
            <Text class="muted">Capsule</Text>
          </VStack>
          <VStack style=".items(center) .gap(6)">
            <Ellipse style=".fill(#818cf8) .stroke(#a5b4fc) .strokeWidth(2) .size(88, 48)" />
            <Text class="muted">Ellipse</Text>
          </VStack>
          <VStack style=".items(center) .gap(6)">
            <Path width="96" height="48" stroke="#10b981" strokeWidth="3" />
            <Text class="muted">Path</Text>
          </VStack>
        </HStack>
      </Card>

      <Card style=".padding(16) .gap(12)">
        <Heading level="2">Direct Rune GPU Canvas &amp; Chart</Heading>
        <HStack style=".gap(14) .items(center) .flexWrap(true)">
          <Chart width="320" height="136" kind="bars" color="#ff5a1f" data="0.38,0.74,0.56,0.92,0.68,0.85" />
          <Canvas width="240" height="136" kind="shapes" stroke="#38bdf8" strokeWidth="3" />
        </HStack>
      </Card>"##,
    )
}

/// Route 11: `/animations` — Analytic Rune springs honoring `prefers-reduced-motion` (`SPEC.md` §10.2).
#[must_use]
pub fn route_animations(state: &ShowcaseState, reduced_motion: bool) -> String {
    let expanded = state.animation_expanded;
    let rm_label = if reduced_motion {
        "Reduced Motion ACTIVE (instant snap, 0ms spring bypass)"
    } else {
        "Full Motion enabled (analytic Rune Spring physics)"
    };
    let spinner_label = if reduced_motion {
        "Reduced Motion Active (0ms snap)"
    } else {
        "Active Spring Motion"
    };
    let box_style = if expanded {
        ".size(360, 76) .background(#ff5a1f) .cornerRadius(16) .padding(14) .shadow(lg) .motion(bouncy)"
    } else {
        ".size(220, 54) .background(#0369a1) .cornerRadius(8) .padding(10) .shadow(sm) .motion(snappy)"
    };
    doc(
        "Springs & Motion",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Analytic Springs &amp; Reduced-Motion Accessibility</Heading>
        <Text id="anim-rm-label" class="muted">{rm_label}</Text>
      </VStack>

      <Card style=".padding(16) .gap(14)">
        <HStack style=".gap(10) .items(center) .flexWrap(true)">
          <Button id="btn-anim-toggle" variant="primary">Toggle Animated Card Size</Button>
          <Button id="btn-toggle-reduced-motion" variant="secondary">Toggle prefers-reduced-motion</Button>
          <Spinner id="anim-spinner" label="{spinner_label}" />
        </HStack>
        <AnimatedBox id="anim-target" style="{box_style}">
          <Text id="anim-target-label" style=".foregroundStyle(#ffffff) .fontWeight(bold)">{state_txt}</Text>
        </AnimatedBox>
      </Card>"#,
            state_txt = if expanded {
                "Expanded Spring Surface (360×76)"
            } else {
                "Compact Surface (220×54)"
            },
        ),
    )
}

/// Route 12: `/media` — Bundled Fyre SVG mark, `Image`, and `AsyncImage` phase slots (`empty`/`success`/`failure`).
#[must_use]
pub fn route_media() -> String {
    doc(
        "Images, SVG & Media",
        "",
        r##"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Images, SVG Assets &amp; AsyncImage Phases</Heading>
        <Text class="muted">Bundled fyre-mark.svg via Rune's native SVG/ImageCache pipeline plus pre-decode &lt;= 4,096px bounds checks.</Text>
      </VStack>

      <Grid columns="3" style=".gap(12)">
        <Card style=".padding(16) .gap(10) .items(center)">
          <Heading level="3">Polychrome Fyre Mark</Heading>
          <Svg src="fyre-mark.svg" width="56" height="56" />
          <Text class="muted">Official SVG mark rasterized cleanly via Rune ImageCache.</Text>
        </Card>

        <Card style=".padding(16) .gap(10) .items(center)">
          <Heading level="3">Bundled Raster PNG</Heading>
          <Image src="fyre-preview.png" width="128" height="80" alt="Fyre GPU gradient" style=".objectFit(cover)" />
          <Text class="muted">GPU texture via FyreAssetSource + .objectFit(cover)</Text>
        </Card>

        <Card style=".padding(16) .gap(10)">
          <Heading level="3">AsyncImage Phases</Heading>
          <AsyncImage src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAYAAAD+Bd/7AAAAxElEQVR42g3KLYsCQQCA4a2GKwZBDBc0aBAxuDAqiqiwYQ2Ke2EQPxBUUETDIeyI4S4IIqYLClMsgv3Clen3K+avvO6THyfZGCH6XeS8iQpd9CWLuaewv2/w7+AkKwuEL5FDH7Wpo7+KmJ8M9pGAv1gUSltEe4r8CFAzD70rY4557PUdnvEoFEJEbYXsDFGDLnrZxCgXe8rCLRWF3DfC/US25qieRI99zLqO3RfhlIlC+owoHJDVDcqbooMAM/Gw6zKEeV7FEGrI7EQzWAAAAABJRU5ErkJggg==" alt="Inline decoded PNG">
            <Template name="phase.empty"><Spinner label="Loading…" /></Template>
            <Template name="phase.success"><Badge variant="success">Loaded · Pixels Decoded</Badge></Template>
            <Template name="phase.failure"><Text>Fallback slot</Text></Template>
          </AsyncImage>
          <AsyncImage src="" phase="failure" alt="Missing asset">
            <Template name="phase.empty"><Spinner label="Pending" /></Template>
            <Template name="phase.failure"><Badge variant="warning">phase.failure slot active</Badge></Template>
          </AsyncImage>
        </Card>
      </Grid>"##,
    )
}

/// Route 13: `/navigation` — Push stack, `Sheet` vs `FullScreenCover`, and FIFO `alert`/`confirm`/`prompt` dialogs.
#[must_use]
pub fn route_navigation(state: &ShowcaseState) -> String {
    let dlg_status = esc_xml(&state.dialog_status);
    doc(
        "Navigation, Modals & Dialogs",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Navigation Stack, Modals &amp; FIFO Dialogs</Heading>
        <Text class="muted">Multi-level push history, distinct Sheet vs FullScreenCover presentations, and queued dialogs.</Text>
      </VStack>

      <Card style=".padding(16) .gap(12)">
        <Heading level="2">Navigation Stack &amp; Modal Presentations</Heading>
        <HStack style=".gap(10) .flexWrap(true)">
          <Button id="nav-push-detail1" variant="primary">Push Detail 1</Button>
          <Button id="nav-open-sheet" variant="secondary">Present Sheet</Button>
          <Button id="nav-open-cover" variant="secondary">Present FullScreenCover</Button>
        </HStack>
      </Card>

      <Card style=".padding(16) .gap(12)">
        <Heading level="2">FIFO Native Dialog Queue (alert / confirm / prompt)</Heading>
        <HStack style=".gap(10) .flexWrap(true)">
          <Button id="dlg-alert" variant="secondary">Queue Alert</Button>
          <Button id="dlg-confirm" variant="secondary">Queue Confirm</Button>
          <Button id="dlg-prompt" variant="primary">Queue Prompt</Button>
        </HStack>
        <Text id="dlg-status" class="muted">{dlg_status}</Text>
      </Card>"#
        ),
    )
}

#[must_use]
pub fn route_navigation_detail(level: u8) -> String {
    let next_btn = if level == 1 {
        r#"<Button id="nav-push-detail2" variant="primary">Push Detail 2</Button>"#
    } else {
        r#"<Button id="nav-pop-root" variant="primary">Pop to Root (/navigation)</Button>"#
    };
    doc(
        &format!("Navigation Detail {level}"),
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Navigation Detail Level {level}</Heading>
        <Text class="muted">Frozen snapshot of the previous route is preserved in the 16-entry LRU cache.</Text>
      </VStack>
      <HStack style=".gap(10) .flexWrap(true)">
        <Button id="nav-go-back" variant="secondary">← Back</Button>
        {next_btn}
      </HStack>"#
        ),
    )
}

/// Route 14: `/lifecycle` — 4-tier `<head>` lifecycle templates (`launch`/`connecting`/`disconnected`/`error`).
#[must_use]
pub fn route_lifecycle(state: &ShowcaseState) -> String {
    let status = esc_xml(&state.lifecycle_status);
    let head_templates = r#"    <Card template="disconnected" presentation="overlay" style=".padding(20) .gap(10) .maxSize(420, 420)">
      <Heading level="2">Connection Interrupted</Heading>
      <Text context="errorMessage">Lost connection to the origin server.</Text>
      <HStack style=".gap(8) .flexWrap(true)">
        <Button id="lc-overlay-retry" action="retry" variant="primary">Retry Connection</Button>
        <Button id="lc-overlay-dismiss" action="back" variant="secondary">Dismiss Overlay</Button>
      </HStack>
    </Card>
    <Card template="error" presentation="replace" style=".padding(20) .gap(10) .maxSize(440, 460)">
      <Heading level="2">Upstream Error</Heading>
      <Text context="statusCode">503</Text>
      <Text context="errorMessage">Service temporarily unavailable.</Text>
      <Text context="failedURL">/lifecycle</Text>
      <HStack style=".gap(8) .flexWrap(true)">
        <Button id="lc-error-retry" action="retry" variant="primary">Retry</Button>
        <Button id="lc-error-reload" action="reload" variant="secondary">Reload</Button>
        <Button id="lc-error-back" action="back" variant="ghost">Back</Button>
      </HStack>
    </Card>"#;

    doc(
        "Lifecycle & Offline Resilience",
        head_templates,
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">4-Tier Lifecycle Templates &amp; Offline Resilience</Heading>
        <Text class="muted">Tier 1 &lt;head&gt; templates · Tier 2 origin cache · Tier 3 App bundle · Tier 4 Built-in fallback.</Text>
      </VStack>

      <Card style=".padding(16) .gap(12)">
        <Heading level="2">Simulate Connection Lifecycle States</Heading>
        <HStack style=".gap(10) .flexWrap(true)">
          <Button id="lc-disconnect" variant="secondary">Simulate Disconnected (Overlay)</Button>
          <Button id="lc-error-503" variant="destructive">Simulate 503 Error (Replace)</Button>
          <Button id="lc-online" variant="primary">Restore Connected</Button>
        </HStack>
        <Text id="lc-status" class="muted">{status}</Text>
      </Card>"#
        ),
    )
}

/// Route 15: `/resiliency` — Intentional diagnostic lab + all 14 standard WAI-ARIA attributes.
#[must_use]
pub fn route_resiliency() -> String {
    doc(
        "Resiliency & Diagnostics Lab",
        "",
        r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Resiliency, Fault Isolation &amp; WAI-ARIA Lab</Heading>
        <Text class="muted">Intentionally triggers FYRE-* guardrails while keeping the entire Rune frame healthy and crash-free.</Text>
      </VStack>

      <Card style=".padding(16) .gap(10)" role="region" aria-label="Fault Isolation Zone" aria-description="Interactive guardrail test zone" aria-labelledby="res-hdr" aria-describedby="res-desc" aria-hidden="false" aria-level="2" aria-disabled="false" aria-selected="true" aria-checked="true" aria-expanded="true" aria-live="polite" aria-valuenow="50" aria-valuemin="0" aria-valuemax="100" aria-valuetext="50 percent">
        <Heading id="res-hdr" level="2">Intentional Fault Isolation Checks</Heading>
        <Text id="res-desc" class="muted">All 14 standard WAI-ARIA attributes (role + 13 aria-*) are mapped directly onto rune::El accessibility semantics.</Text>

        <ExplodingDemo />
        <UnknownFutureWidget><Text class="muted">Children of FYRE-TAG-001 unknown tag still render transparently!</Text></UnknownFutureWidget>
        <vstack><Text class="muted">Casing typo &lt;vstack&gt; triggers FYRE-TAG-002 hint ("Did you mean &lt;VStack&gt;?").</Text></vstack>
        <Box style=".nonExistentModifier(42) .padding(abc) .fill(#ff0000)">
          <Text class="muted">Invalid modifier (FYRE-MOD-001), bad arg (FYRE-MOD-002), shape-only .fill on Box (FYRE-MOD-003).</Text>
        </Box>
        <Box width="NaN" opacity="999">
          <Text class="muted">Sanitized NaN / out-of-range attributes via SafeAttributes (FYRE-ATTR-001).</Text>
        </Box>
      </Card>"#,
    )
}

/// Route 16: `/benchmark` — 200-op incremental `RenderOp` diff burst & live microsecond latency readout.
#[must_use]
pub fn route_benchmark(state: &ShowcaseState) -> String {
    let us = format!("{:.1} µs", state.bench_last_us);
    let ops = state.bench_ops_applied;
    let mut cells = String::new();
    for i in 0..8usize {
        let tick = state.bench_cell_ticks[i];
        let label = if tick == 0 {
            format!("Cell {i:02} · idle")
        } else {
            format!("Cell {i:02} · tick {tick}")
        };
        cells.push_str(&format!(
            r#"        <VStack class="metric-card"><Text id="bench-cell-{i}">{label}</Text></VStack>
"#
        ));
    }
    doc(
        "Benchmark Stress Test",
        "",
        &format!(
            r#"      <VStack class="hero-card">
        <Heading level="1" class="hero-title">Incremental RenderOp Diff Benchmark</Heading>
        <Text class="muted">Applies a live 200-operation atomic RenderCommit burst through crane-mock &amp; FyreNodeStore.</Text>
      </VStack>

      <Card style=".padding(16) .gap(12)">
        <HStack style=".items(center) .justify(between) .width(full) .gap(10) .flexWrap(true)">
          <VStack style=".gap(4)">
            <Text class="muted">Last 200-Op Commit Latency</Text>
            <Heading id="bench-latency" level="2">{us}</Heading>
            <Text id="bench-ops" class="muted">Total benchmark ops applied: {ops}</Text>
          </VStack>
          <Button id="btn-run-bench" variant="primary">Run 200-Op Diff Burst</Button>
        </HStack>
      </Card>

      <Grid columns="4" style=".gap(8)">
{cells}      </Grid>"#
        ),
    )
}
