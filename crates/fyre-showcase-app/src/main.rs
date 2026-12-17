//! Fyre Rune Showcase desktop binary (`fyre-rune`).
//!
//! Supports:
//! - Interactive 16-route showcase window with WCAG AA Light & Dark themes, native macOS
//!   standard menus (`⌘Q`/`⌘W`/`⌘C`/`⌘X`/`⌘V`/`⌘A`) + `⌘R`/`⌘I`/`⌘T` View actions,
//!   dynamic window title, and live 3-tab syntax-highlighted Source Inspector (`fyre.clipboard`).
//! - `--route /path` (start on any of the 16 canonical routes)
//! - `--theme light|dark` (select initial polarity)
//! - `--inspector` (open 3-tab Source Inspector on launch)
//! - `--check` / `--headless-check` (full 16-route headless Runtime verification)
//! - `--bench` (Release performance budget benchmarks)
//! - `--snap <path.png>` (real offscreen GPU 1280×800 PNG capture)

use std::path::{Path, PathBuf};
use std::time::Instant;

use fyre_bridge::{
    FyreColorScheme, FyreNodeId, FyreNodeKind, FyreSubtreeNode, RenderCommit, RenderOp,
};
use fyre_rune::renderer::RuneThemePalette;
use fyre_rune::{
    FyreNodeStore, RuneModifierParser, sync_geometry_from_runtime,
};
use fyre_showcase_kit::{
    HighlightTokenKind, InspectorTab, SHOWCASE_ROUTES, ShowcaseController, tokenize_source_line,
};
use rune::el::{Cursor, ScrollSpec};
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};
use rune::{
    App, AppSpec, Color, Cx, El, Env, Family, Key, KeyEvent, MenuItem, Runtime, Shortcut, Span,
    SurfaceFit, TextStyle, Titlebar, Tx, col, el, rich, row, spacer, text,
};

struct CliArgs {
    route: String,
    theme: FyreColorScheme,
    inspector: bool,
    check: bool,
    bench: bool,
    snap: Option<PathBuf>,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            route: "/counter".to_owned(),
            theme: FyreColorScheme::Dark,
            inspector: false,
            check: false,
            bench: false,
            snap: None,
        }
    }
}

fn parse_cli_args() -> CliArgs {
    let mut cfg = CliArgs::default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--route" if i + 1 < args.len() => {
                cfg.route = args[i + 1].clone();
                i += 2;
            }
            "--theme" if i + 1 < args.len() => {
                cfg.theme = if args[i + 1].eq_ignore_ascii_case("light") {
                    FyreColorScheme::Light
                } else {
                    FyreColorScheme::Dark
                };
                i += 2;
            }
            "--inspector" => {
                cfg.inspector = true;
                i += 1;
            }
            "--check" | "--headless-check" => {
                cfg.check = true;
                i += 1;
            }
            "--bench" => {
                cfg.bench = true;
                i += 1;
            }
            "--snap" if i + 1 < args.len() => {
                cfg.snap = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            _ => i += 1,
        }
    }
    cfg
}

fn render_showcase_shell(ctrl: &ShowcaseController, cx: &mut Cx<ShowcaseController>) -> El {
    cx.reduced_motion(ctrl.app.engine.reduced_motion());
    let insets = cx.chrome_insets();
    let (win_w, _win_h) = cx.window_size();
    let compact_window = win_w > 0.0 && win_w < 1060.0;
    let sidebar_w = if compact_window { 212.0 } else { 238.0 };
    let inspector_w = if compact_window { 340.0 } else { 420.0 };

    let scheme = ctrl.color_scheme();
    let p = RuneThemePalette::for_scheme(scheme);
    let sidebar_bg = if p.dark {
        Color::srgb(0x0d1324)
    } else {
        Color::srgb(0xf1f5f9)
    };
    let toolbar_bg = if p.dark {
        Color::srgb(0x0f172a)
    } else {
        Color::WHITE
    };
    let active_row_bg = if p.dark {
        Color::srgb(0x1e293b)
    } else {
        Color::srgb(0xe2e8f0)
    };
    let hover_row_bg = if p.dark {
        Color::srgb(0x172036)
    } else {
        Color::srgb(0xe9eef5)
    };

    // 1. Left Navigation Sidebar (238px)
    let brand_logo = match ctrl.app.engine.image_loader().load_sync("fyre-mark.svg") {
        fyre_rune::LoadedImage::Ready { image, .. } => {
            el().size(28.0, 28.0).pixels_fit(image.pixels(), SurfaceFit::Fit)
        }
        fyre_rune::LoadedImage::Failed(_) => el().size(28.0, 28.0).radius(8.0).fill(p.accent),
    };

    let sidebar_header = row()
        .w_full()
        .px(14.0)
        .py(14.0)
        .gap(10.0)
        .items_center()
        .border(1.0, p.border)
        .child(brand_logo)
        .child(
            col()
                .gap(2.0)
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(
                            text("Fyre")
                                .font(TextStyle::new(17.0, 700.0))
                                .color(p.text_primary),
                        )
                        .child(
                            row()
                                .px(6.0)
                                .py(2.0)
                                .radius(5.0)
                                .fill(p.accent)
                                .child(
                                    text("RUNE")
                                        .font(TextStyle::new(10.0, 700.0))
                                        .color(p.accent_text),
                                ),
                        ),
                )
                .child(
                    text("client-spec v1.2.0 · GPU")
                        .font(TextStyle::new(11.0, 400.0))
                        .color(p.text_muted),
                ),
        );

    let mut route_list = col()
        .key("sidebar-routes")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(8.0)
        .gap(3.0)
        .scroll(ScrollSpec::default());

    let mut last_category = "";
    for route in SHOWCASE_ROUTES {
        if route.category != last_category {
            last_category = route.category;
            route_list = route_list.child(
                row().px(10.0).pt(8.0).pb(3.0).child(
                    text(route.category.to_ascii_uppercase())
                        .font(TextStyle::new(10.0, 700.0))
                        .color(p.text_muted),
                ),
            );
        }
        let active = ctrl.current_path == route.path
            || (route.path == "/navigation" && ctrl.current_path.starts_with("/navigation/"));
        let path = route.path;
        let title = route.title;
        let mut item = row()
            .key(format!("nav-item-{}", route.index))
            .role("button")
            .label(title)
            .w_full()
            .px(10.0)
            .py(7.0)
            .radius(7.0)
            .gap(8.0)
            .items_center()
            .cursor(Cursor::Pointer)
            .fill(if active { active_row_bg } else { Color::TRANSPARENT })
            .hover_fill(hover_row_bg)
            .on_press(move |s: &mut ShowcaseController, tx: &mut Tx| {
                s.navigate(path);
                tx.set_title(format!("Fyre Rune — {title}"));
                tx.instant();
            });

        item = item.child(
            el().size(4.0, 16.0)
                .radius(2.0)
                .fill(if active { p.accent } else { Color::TRANSPARENT }),
        );
        item = item.child(
            text(format!("{:02}  {}", route.index, route.title))
                .font(TextStyle::new(12.5, if active { 600.0 } else { 400.0 }))
                .color(if active { p.text_primary } else { p.text_muted })
                .truncate(),
        );
        route_list = route_list.child(item);
    }

    let mut sidebar = col()
        .key("showcase-sidebar")
        .w(sidebar_w)
        .h_full()
        .min_h(0.0)
        .fill(sidebar_bg)
        .border(1.0, p.border);
    if insets.leading > 0.0 || insets.top > 0.0 {
        let drag_h = insets.height.max(38.0).max(insets.top);
        sidebar = sidebar.child(
            row()
                .key("sidebar-titlebar-drag")
                .w_full()
                .h(drag_h)
                .window_drag(),
        );
    }
    let sidebar = sidebar.child(sidebar_header).child(route_list);

    // 2. Top Toolbar (50px + draggable window region + trailing OS caption inset)
    let can_back = ctrl
        .app
        .engine
        .session(ctrl.app.tab_id)
        .is_some_and(|s| s.navigation.can_go_back());
    let can_fwd = ctrl
        .app
        .engine
        .session(ctrl.app.tab_id)
        .is_some_and(|s| s.navigation.can_go_forward());

    let toolbar = row()
        .key("showcase-toolbar")
        .w_full()
        .h(50.0 + insets.top)
        .pt(insets.top)
        .pl(14.0)
        .pr(insets.trailing.max(14.0))
        .gap(8.0)
        .items_center()
        .fill(toolbar_bg)
        .border(1.0, p.border)
        .window_drag()
        .child(toolbar_btn("toolbar-back", "←", can_back, p, |s, tx| {
            let _ = s.go_back();
            tx.instant();
        }))
        .child(toolbar_btn("toolbar-fwd", "→", can_fwd, p, |s, tx| {
            let _ = s.go_forward();
            tx.instant();
        }))
        .child(toolbar_btn("toolbar-reload", "↻", true, p, |s, tx| {
            s.reload();
            tx.instant();
        }))
        .child(
            row()
                .px(10.0)
                .py(5.0)
                .radius(6.0)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .child(
                    text(ctrl.current_path.clone())
                        .font({
                            let mut ts = TextStyle::new(12.0, 500.0);
                            ts.family = Family::SystemMono;
                            ts
                        })
                        .color(p.text_primary),
                ),
        )
        .child(
            row()
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .fill(p.surface_alt)
                .child(
                    text("text/rune+vml")
                        .font({
                            let mut ts = TextStyle::new(11.0, 500.0);
                            ts.family = Family::SystemMono;
                            ts
                        })
                        .color(p.sky),
                ),
        )
        .child(spacer())
        .child(
            row()
                .key("toolbar-theme")
                .role("button")
                .label("Toggle Light or Dark theme")
                .px(10.0)
                .py(6.0)
                .radius(7.0)
                .fill(p.secondary_bg)
                .hover_fill(p.secondary_hover)
                .border(1.0, p.border)
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut ShowcaseController, tx: &mut Tx| {
                    s.toggle_theme();
                    s.app.engine.flush_side_effects_to_tx::<ShowcaseController>(tx);
                    tx.instant();
                })
                .child(
                    text(if p.dark { "☀ Light" } else { "☾ Dark" })
                        .font(TextStyle::new(12.0, 600.0))
                        .color(p.text_primary),
                ),
        )
        .child(
            row()
                .key("toolbar-inspector")
                .role("button")
                .label("Toggle Source Inspector")
                .px(10.0)
                .py(6.0)
                .radius(7.0)
                .fill(if ctrl.inspector_open { p.accent } else { p.secondary_bg })
                .hover_fill(if ctrl.inspector_open { p.accent_hover } else { p.secondary_hover })
                .border(1.0, if ctrl.inspector_open { p.accent } else { p.border })
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut ShowcaseController| {
                    s.inspector_open = !s.inspector_open;
                })
                .child(
                    text("</> Source")
                        .font(TextStyle::new(12.0, 600.0))
                        .color(if ctrl.inspector_open { p.accent_text } else { p.text_primary }),
                ),
        );

    // 3. Center Live Fyre VML/VSS Viewport (wrapped cleanly to route events into ShowcaseController!)
    let live_vml_tree = render_showcase_active_tab(ctrl);
    let mut workspace_row = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .child(
            col()
                .key("showcase-viewport")
                .grow(1.0)
                .h_full()
                .min_h(0.0)
                .min_w(0.0)
                .mount_whole()
                .fill(p.canvas_bg)
                .child(live_vml_tree),
        );

    // 4. Optional 3-Tab Monospace Syntax-Highlighted Source Inspector
    if ctrl.inspector_open {
        workspace_row = workspace_row.child(render_source_inspector(ctrl, p, inspector_w));
    }

    row()
        .key("showcase-root")
        .w_full()
        .h_full()
        .fill(p.canvas_bg)
        .child(sidebar)
        .child(
            col()
                .grow(1.0)
                .h_full()
                .min_h(0.0)
                .min_w(0.0)
                .child(toolbar)
                .child(workspace_row),
        )
}

/// Renders the live Fyre tab bound directly to `ShowcaseController` as its `FyreRuneState`.
fn render_showcase_active_tab(ctrl: &ShowcaseController) -> El {
    ctrl.app.render_active_tab_for::<ShowcaseController>()
}

fn toolbar_btn(
    key: &'static str,
    label: &'static str,
    enabled: bool,
    p: RuneThemePalette,
    on_click: fn(&mut ShowcaseController, &mut Tx),
) -> El {
    let mut b = row()
        .key(key)
        .role("button")
        .label(label)
        .px(9.0)
        .py(5.0)
        .radius(6.0)
        .fill(p.secondary_bg)
        .border(1.0, p.border);
    if enabled {
        b = b
            .hover_fill(p.secondary_hover)
            .cursor(Cursor::Pointer)
            .on_press(on_click);
    } else {
        b = b.disabled(true).opacity(0.45);
    }
    b.child(
        text(label)
            .font(TextStyle::new(13.0, 600.0))
            .color(p.text_primary),
    )
}

fn render_source_inspector(ctrl: &ShowcaseController, p: RuneThemePalette, width: f32) -> El {
    let panel_bg = if p.dark {
        Color::srgb(0x0c1222)
    } else {
        Color::srgb(0xf8fafc)
    };
    let code_bg = if p.dark {
        Color::srgb(0x080d1a)
    } else {
        Color::WHITE
    };

    let mut tab_bar = row()
        .w_full()
        .flex_wrap()
        .px(10.0)
        .py(8.0)
        .gap(6.0)
        .items_center()
        .fill(panel_bg)
        .border(1.0, p.border);

    for tab in InspectorTab::all() {
        let active = ctrl.inspector_tab == tab;
        tab_bar = tab_bar.child(
            row()
                .key(format!("inspector-tab-{}", tab.label()))
                .role("tab")
                .checked(active)
                .px(9.0)
                .py(5.0)
                .radius(6.0)
                .fill(if active { p.accent } else { p.secondary_bg })
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut ShowcaseController| {
                    s.inspector_tab = tab;
                    s.copied_feedback = None;
                })
                .child(
                    text(tab.label())
                        .font({
                            let mut ts = TextStyle::new(11.5, 600.0);
                            ts.family = Family::SystemMono;
                            ts
                        })
                        .color(if active { p.accent_text } else { p.text_primary }),
                ),
        );
    }

    let copy_label = ctrl
        .copied_feedback
        .clone()
        .unwrap_or_else(|| "Copy".to_owned());

    tab_bar = tab_bar.child(spacer()).child(
        row()
            .key("inspector-copy")
            .role("button")
            .label("Copy source to clipboard")
            .px(10.0)
            .py(5.0)
            .radius(6.0)
            .fill(p.secondary_bg)
            .hover_fill(p.secondary_hover)
            .border(1.0, p.border)
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut ShowcaseController, tx: &mut Tx| {
                let _ = s.copy_inspector_source(tx);
            })
            .child(
                text(copy_label)
                    .font(TextStyle::new(11.5, 600.0))
                    .color(p.text_primary),
            ),
    );

    let source = ctrl.active_inspector_source();
    let is_vml = ctrl.inspector_tab == InspectorTab::Vml;

    let mut code_style = TextStyle::new(11.5, 400.0);
    code_style.family = Family::SystemMono;
    code_style.line_height = 17.0;

    let mut code_lines = col()
        .key("inspector-code-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .padding(12.0)
        .gap(2.0)
        .fill(code_bg)
        .clip_soft(0.0)
        .scroll(ScrollSpec::default());

    for (idx, line) in source.lines().enumerate() {
        let tokens = tokenize_source_line(line, is_vml);
        let num_str = format!("{:>3}", idx + 1);
        let mut code_str = String::with_capacity(line.len());
        let mut spans = Vec::with_capacity(tokens.len());
        for tok in tokens {
            let start = code_str.len();
            code_str.push_str(&tok.text);
            let end = code_str.len();
            let c = syntax_color(tok.kind, p.dark);
            spans.push(Span::new(start, end).color(c).mono());
        }
        if code_str.is_empty() {
            code_str.push(' ');
        }
        code_lines = code_lines.child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(10.0)
                .items_start()
                .child(
                    text(num_str)
                        .w(24.0)
                        .font(code_style)
                        .color(p.text_muted),
                )
                .child(
                    rich(code_str, spans)
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .font(code_style)
                        .color(p.text_primary)
                        .wrap(),
                ),
        );
    }

    col()
        .key("source-inspector-panel")
        .w(width)
        .h_full()
        .min_h(0.0)
        .clip_soft(0.0)
        .fill(panel_bg)
        .border(1.0, p.border)
        .child(tab_bar)
        .child(code_lines)
}

fn syntax_color(kind: HighlightTokenKind, dark: bool) -> Color {
    if dark {
        match kind {
            HighlightTokenKind::Plain => Color::srgb(0xe2e8f0),
            HighlightTokenKind::Tag => Color::srgb(0x38bdf8),
            HighlightTokenKind::Attribute => Color::srgb(0xfbbf24),
            HighlightTokenKind::StringLit => Color::srgb(0x34d399),
            HighlightTokenKind::Keyword => Color::srgb(0xc084fc),
            HighlightTokenKind::Modifier => Color::srgb(0xfb923c),
            HighlightTokenKind::Comment => Color::srgb(0x64748b),
        }
    } else {
        match kind {
            HighlightTokenKind::Plain => Color::srgb(0x1e293b),
            HighlightTokenKind::Tag => Color::srgb(0x0369a1),
            HighlightTokenKind::Attribute => Color::srgb(0xb45309),
            HighlightTokenKind::StringLit => Color::srgb(0x047857),
            HighlightTokenKind::Keyword => Color::srgb(0x7e22ce),
            HighlightTokenKind::Modifier => Color::srgb(0xc2410c),
            HighlightTokenKind::Comment => Color::srgb(0x64748b),
        }
    }
}

fn run_headless_check(theme: FyreColorScheme) {
    let dark = theme == FyreColorScheme::Dark;
    let ctrl = ShowcaseController::new("/counter", theme, true);
    let mut rt = Runtime::new(
        ctrl,
        render_showcase_shell,
        (1280.0, 800.0),
        Env::new(dark, 2.0),
    );
    let mut total_nodes = 0usize;
    for route in SHOWCASE_ROUTES {
        rt.state.navigate(route.path);
        rt.invalidate();
        rt.frame(0.0);
        let nodes = rt
            .state
            .app
            .engine
            .session(rt.state.app.tab_id)
            .map_or(0, |s| s.store.len());
        let el_count = rt.elements().len();
        assert!(nodes > 0, "route {} produced 0 VML nodes", route.path);
        assert!(el_count > 0, "route {} laid out 0 Rune elements", route.path);
        total_nodes += nodes;
    }
    println!(
        "[PASS] fyre-rune headless 16-route sweep: 16/16 routes rendered ({total_nodes} VML nodes across all routes)"
    );
}

fn run_benchmarks() {
    // 1. 200-op incremental RenderCommit diff latency
    let mut ctrl = ShowcaseController::new("/benchmark", FyreColorScheme::Dark, false);
    let tab_id = ctrl.app.tab_id;
    let t0 = Instant::now();
    let mut ops = Vec::with_capacity(200);
    if let Some(sess) = ctrl.app.engine.session(tab_id) {
        for i in 0..200usize {
            if let Some(nid) = sess.store.find_by_dom_id(&format!("bench-cell-{}", i % 8)) {
                ops.push(RenderOp::SetAttribute {
                    node_id: nid,
                    name: "data-tick".to_owned(),
                    value: i.to_string(),
                });
            }
        }
    }
    let _ = ctrl.app.engine.host_mut().emit_ops(tab_id, ops);
    ctrl.app.engine.pump_host_events();
    let diff_us = t0.elapsed().as_secs_f64() * 1_000_000.0;

    // 2. 2,000-depth iterative FyreNodeStore ingestion
    let t_deep = Instant::now();
    let mut deepest = FyreSubtreeNode {
        id: FyreNodeId(2001),
        kind: FyreNodeKind::Text,
        tag: "#text".to_owned(),
        text: "leaf-2000".to_owned(),
        attributes: Default::default(),
        children: Vec::new(),
        inline_style: None,
        resolved_styles: Vec::new(),
        control_state: None,
        interaction_states: Default::default(),
    };
    for depth in (1..=2000u64).rev() {
        deepest = FyreSubtreeNode {
            id: FyreNodeId(depth),
            kind: FyreNodeKind::Element,
            tag: "VStack".to_owned(),
            text: String::new(),
            attributes: Default::default(),
            children: vec![deepest],
            inline_style: None,
            resolved_styles: Vec::new(),
            control_state: None,
            interaction_states: Default::default(),
        };
    }
    let mut deep_store = FyreNodeStore::new();
    deep_store
        .apply_commit(&RenderCommit {
            tab_id: fyre_bridge::FyreTabId(1),
            sequence: 1,
            timestamp_ns: 0,
            ops: vec![RenderOp::ReplaceRoot { root: deepest }],
            style_table: Vec::new(),
            diagnostics: Vec::new(),
        })
        .expect("deep 2000 commit");
    let deep_ms = t_deep.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(deep_store.max_depth_iterative(), 2001);

    // 3. ModifierParser LRU throughput (10,000 cached parses)
    let parser = RuneModifierParser::new();
    let sample_style = ".padding(16) .background(#131b2e) .cornerRadius(12) .border(1, #334155) .shadow(md)";
    let t_mod = Instant::now();
    for _ in 0..10_000 {
        let parsed = parser.parse_chain(sample_style);
        assert_eq!(parsed.calls.len(), 5);
    }
    let mod_ms = t_mod.elapsed().as_secs_f64() * 1000.0;

    // 4. Live GeometrySnapshot synchronization on a full 1280×800 Rune Runtime frame
    let mut rt = Runtime::new(
        fyre_rune::FyreRuneAppState::new(ctrl.app.engine, tab_id),
        |s, _| s.render_active_tab(),
        (1280.0, 800.0),
        Env::new(true, 2.0),
    );
    let t_frame = Instant::now();
    rt.frame(0.0);
    let frame_ms = t_frame.elapsed().as_secs_f64() * 1000.0;
    let tracked = sync_geometry_from_runtime(&rt);

    println!("    200-op incremental RenderOp diff:   {diff_us:.1} µs");
    println!("    2,000-depth iterative store commit: {deep_ms:.2} ms (depth = 2001)");
    println!("    10,000 cached modifier parses:      {mod_ms:.2} ms");
    println!("    1280x800 Rune Runtime layout frame: {frame_ms:.2} ms ({tracked} geometry rects)");
}

fn capture_offscreen_png(cfg: &CliArgs, out_path: &Path) {
    let dark = cfg.theme == FyreColorScheme::Dark;
    let scale = 2.0f32;
    let logical_w = 1280.0f32;
    let logical_h = 800.0f32;
    let px_w = (logical_w * scale) as u32;
    let px_h = (logical_h * scale) as u32;

    let ctrl = ShowcaseController::new(&cfg.route, cfg.theme, cfg.inspector);
    let mut rt = Runtime::new(
        ctrl,
        render_showcase_shell,
        (logical_w, logical_h),
        Env::new(dark, scale),
    );

    let gpu = Gpu::headless();
    let target = Offscreen::new(&gpu.device, px_w, px_h);
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    rt.set_srgb_blend(renderer.srgb_blend());
    // Step 2 frames so images/layouts/springs settle cleanly.
    rt.frame(0.0);
    rt.frame(0.016);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    let rgba = target.read(&gpu.device);

    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    write_png(out_path, px_w, px_h, &rgba).expect("write offscreen PNG");
    println!(
        "[SNAP] Wrote {}x{} PNG -> {}",
        px_w,
        px_h,
        out_path.display()
    );
}

fn handle_global_key(state: &mut ShowcaseController, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || ev.mods.ctrl {
        if let Key::Text(ref t) = ev.key {
            match t.to_ascii_lowercase().as_str() {
                "r" => {
                    state.reload();
                    tx.instant();
                    return true;
                }
                "i" => {
                    state.inspector_open = !state.inspector_open;
                    return true;
                }
                "t" => {
                    state.toggle_theme();
                    state
                        .app
                        .engine
                        .flush_side_effects_to_tx::<ShowcaseController>(tx);
                    tx.instant();
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

fn main() {
    let cfg = parse_cli_args();
    if cfg.bench {
        run_benchmarks();
        return;
    }
    if cfg.check {
        run_headless_check(cfg.theme);
        return;
    }
    if let Some(ref snap_path) = cfg.snap {
        capture_offscreen_png(&cfg, snap_path);
        return;
    }

    let initial = ShowcaseController::new(&cfg.route, cfg.theme, cfg.inspector);
    let mut spec = AppSpec::new(
        "Fyre Rune Showcase",
        (1280.0, 800.0),
        || ShowcaseController::new("/counter", FyreColorScheme::Dark, false),
        render_showcase_shell,
    );
    spec.min_size = Some((920.0, 620.0));
    spec.on_key = Some(handle_global_key);

    let mut reload_item = MenuItem::new("Reload Route", |s: &mut ShowcaseController, tx| {
        s.reload();
        tx.instant();
    })
    .menu("View");
    if let Ok(sc) = "cmd+r".parse::<Shortcut>() {
        reload_item = reload_item.key_equivalent(sc);
    }

    let mut inspector_item =
        MenuItem::new("Toggle Source Inspector", |s: &mut ShowcaseController, _| {
            s.inspector_open = !s.inspector_open;
        })
        .menu("View");
    if let Ok(sc) = "cmd+i".parse::<Shortcut>() {
        inspector_item = inspector_item.key_equivalent(sc);
    }

    let mut theme_item = MenuItem::new("Toggle Light / Dark Theme", |s: &mut ShowcaseController, tx| {
        s.toggle_theme();
        s.app.engine.flush_side_effects_to_tx::<ShowcaseController>(tx);
        tx.instant();
    })
    .menu("View");
    if let Ok(sc) = "cmd+t".parse::<Shortcut>() {
        theme_item = theme_item.key_equivalent(sc);
    }

    App::new(spec)
        .titlebar(Titlebar::new(40.0))
        .with_state(initial)
        .menu_item(reload_item)
        .menu_item(inspector_item)
        .menu_item(theme_item)
        .run();
}
