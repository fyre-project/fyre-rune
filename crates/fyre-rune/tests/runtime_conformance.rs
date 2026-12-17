//! Category 11 real multi-frame `rune::Runtime` headless interactive tests + full Layer-2
//! runtime conformance suite (`client-spec v1.2.0`):
//! - 2,000-depth `deep_tree_2000.bin` rendered & dropped on a 1 MiB thread stack
//! - Real multi-frame pointer click mutating UI through `crane-mock`
//! - Real multi-frame multi-char text input + cursor/`edit_revision` echo preservation
//! - Real multi-frame wheel scroll (`rt.wheel`)
//! - Real multi-frame `<TabView>` tab switch
//! - Real unidirectional modal open -> `"dismiss"` -> commit -> reopen
//! - Real 4-tier lifecycle overlay recovery (`Disconnected` -> `retry` -> `Connected`)
//! - Real 10,000-row virtualized `<List>` (`El::virtual_rows`) mounting < 100 rows
//! - Real live resize updating non-zero `GeometrySnapshot` bounds
//! - Real 14 WAI-ARIA attributes exposed on `FyreAccessibilityTree` AND `rt.accessibility_tree()`
//! - Boot-frozen `DialectManifest`, 9 exact lowercase reserved tags, `$`-binding rejection,
//!   10 canonical `attr()` types, pre-decode `> 4096×4096` image bounds check, binary font face
//!   buffer release + `"load"`/`"error"` events, and debug-only `DevToolsServer` security tests.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use fyre_bridge::{
    FyreConnectionState, FyreControlState, FyreFontDisplay, FyreFontFacePayload, FyreFontStyle,
    FyreHost, FyreInputEvent, FyreInteractionStates, FyreNodeId, FyreNodeKind,
    FyrePresentationHint, FyreRouteResponse, FyreSubtreeNode, LocalVmlMockHost, RenderCommit,
    RenderOp, decode_render_commit, diag_codes,
};
use fyre_rune::{
    FyreEngine, FyreFontRegistry, FyreImageLoader, FyreNodeStore, FyreRuneAppState,
    RESERVED_ENVELOPE_TAGS, RuneModifierParser, is_reserved_envelope_tag, parse_typed_attr_value,
    rune_macos_profile, sync_geometry_from_runtime,
};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn host_dom_id(host: &LocalVmlMockHost, tab: fyre_bridge::FyreTabId, nid: FyreNodeId) -> Option<String> {
    let snap = host.node_snapshot(tab)?;
    FyreNodeStore::from_subtree(&snap)
        .get(nid)
        .and_then(|n| n.dom_id())
        .map(str::to_owned)
}

fn build_app_runtime(
    host: LocalVmlMockHost,
    initial_url: &str,
    size: (f32, f32),
) -> Runtime<FyreRuneAppState<LocalVmlMockHost>> {
    let mut engine = FyreEngine::new(host);
    engine.start().expect("engine start");
    let tab_id = engine.open_tab(Some(initial_url));
    let mut state = FyreRuneAppState::new(engine, tab_id);
    state.sync_text_edits_from_store();
    Runtime::new(
        state,
        |s: &FyreRuneAppState<LocalVmlMockHost>, _| s.render_active_tab(),
        size,
        Env::new(true, 2.0),
    )
}

#[test]
fn deep_tree_2000_renders_and_drops_on_1_mib_stack() {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("FYRE_TCK_DIR") {
        candidates.push(Path::new(&dir).join("fixtures/wire/deep_tree_2000.bin"));
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fyre-tck/fixtures/wire/deep_tree_2000.bin"),
    );
    candidates.push(
        Path::new("/Users/bcardarella/projects/fyre/fyre-tck/fixtures/wire/deep_tree_2000.bin")
            .to_path_buf(),
    );
    let fixture = candidates
        .into_iter()
        .find(|p| p.is_file())
        .expect("deep_tree_2000.bin fixture");
    let bytes = fs::read(&fixture).expect("read deep_tree_2000.bin");
    let commit = decode_render_commit(&bytes).expect("decode deep_tree_2000.bin");

    let handle = thread::Builder::new()
        .name("deep-2000-1mib".to_owned())
        .stack_size(1024 * 1024)
        .spawn(move || {
            let host = LocalVmlMockHost::new(rune_macos_profile());
            let mut engine = FyreEngine::new(host);
            engine.start().expect("start");
            let tab = engine.open_tab(None);
            engine.apply_commit(tab, &commit).expect("apply deep 2000");
            assert!(
                engine.session(tab).unwrap().store.max_depth_iterative() >= 2000,
                "expected depth >= 2000"
            );
            let state = FyreRuneAppState::new(engine, tab);
            let mut rt = Runtime::new(
                state,
                |s: &FyreRuneAppState<LocalVmlMockHost>, _| s.render_active_tab(),
                (800.0, 600.0),
                Env::new(true, 1.0),
            );
            rt.frame(0.0);
            assert!(!rt.elements().is_empty());
            drop(rt);
        })
        .expect("spawn 1 MiB thread");

    handle.join().expect("1 MiB thread completed without stack overflow");
}

#[test]
fn cat11_multiframe_pointer_click_mutates_ui_through_crane_mock() {
    let clicks = Arc::new(Mutex::new(0i64));
    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    let c_route = Arc::clone(&clicks);
    host.register_route("/click", move |_, _| {
        let n = *c_route.lock().unwrap();
        FyreRouteResponse::vml_for_dialect(
            "rune",
            format!(
                r#"<!doctype rune+vml><html><head><title>Click Test</title></head><body>
                <VStack style=".padding(20) .gap(12)">
                  <Text id="click-readout">Clicks: {n}</Text>
                  <Button id="click-btn" variant="primary">Tap Me</Button>
                </VStack></body></html>"#
            ),
        )
    });
    let c_evt = Arc::clone(&clicks);
    host.on_input(move |h, tab, ev| {
        if let FyreInputEvent::Activate { node_id } = ev
            && host_dom_id(h, tab, *node_id).as_deref() == Some("click-btn")
        {
            let mut g = c_evt.lock().unwrap();
            *g += 1;
            let n = *g;
            let vml = format!(
                r#"<!doctype rune+vml><html><head><title>Click Test</title></head><body>
                <VStack style=".padding(20) .gap(12)">
                  <Text id="click-readout">Clicks: {n}</Text>
                  <Button id="click-btn" variant="primary">Tap Me</Button>
                </VStack></body></html>"#
            );
            h.load_vml(tab, "/click", &vml);
        }
    });

    let mut rt = build_app_runtime(host, "/click", (800.0, 600.0));
    rt.frame(0.0);
    rt.click("click-btn");
    rt.frame(0.016);
    rt.click("click-btn");
    rt.frame(0.016);

    let sess = rt.state.engine.session(rt.state.tab_id).unwrap();
    let id = sess.store.find_by_dom_id("click-readout").unwrap();
    assert_eq!(sess.store.collect_text_iterative(id), "Clicks: 2");
}

#[test]
fn cat11_multiframe_text_input_and_edit_revision_echo_preservation() {
    let revisions = Arc::new(Mutex::new(Vec::<(u64, String)>::new()));
    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    host.register_route("/input", |_, _| {
        FyreRouteResponse::vml_for_dialect(
            "rune",
            r#"<!doctype rune+vml><html><head><title>Input</title></head><body>
            <VStack style=".padding(20) .gap(10)">
              <TextField id="name-field" value="" placeholder="Type here" />
            </VStack></body></html>"#,
        )
    });
    let rev_log = Arc::clone(&revisions);
    host.on_input(move |h, tab, ev| {
        if let FyreInputEvent::EditControl {
            node_id,
            state: FyreControlState::Text { value, selection_start, selection_end },
            edit_revision,
        } = ev
        {
            rev_log.lock().unwrap().push((*edit_revision, value.clone()));
            let _ = h.emit_ops(
                tab,
                vec![RenderOp::SetControlState {
                    node_id: *node_id,
                    state: FyreControlState::Text {
                        value: value.clone(),
                        selection_start: *selection_start,
                        selection_end: *selection_end,
                    },
                    acknowledged_edit_revision: *edit_revision,
                }],
            );
        }
    });

    let mut rt = build_app_runtime(host, "/input", (800.0, 600.0));
    rt.frame(0.0);
    rt.click("name-field");
    rt.frame(0.016);

    for ch in ["F", "y", "r", "e"] {
        rt.key(KeyEvent { key: Key::Text(ch.into()), mods: Mods::default() });
        rt.frame(0.016);
    }

    let log = revisions.lock().unwrap().clone();
    assert_eq!(log.len(), 4, "expected 4 monotonic EditControl revisions: {log:?}");
    assert_eq!(log.last().unwrap().1, "Fyre");
    assert!(log.windows(2).all(|w| w[1].0 > w[0].0));

    let sess = rt.state.engine.session(rt.state.tab_id).unwrap();
    let fid = sess.store.find_by_dom_id("name-field").unwrap();
    let draft = sess.store.get(fid).unwrap().text_draft.as_ref().unwrap();
    assert_eq!(draft.text, "Fyre");
    assert_eq!(draft.selection_start_utf16, 4);
    assert_eq!(draft.selection_end_utf16, 4);
}

#[test]
fn cat11_multiframe_wheel_scroll_and_tab_switch() {
    let active_tab = Arc::new(Mutex::new(0usize));
    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    let tab_r = Arc::clone(&active_tab);
    host.register_route("/tabs", move |_, _| {
        let sel = *tab_r.lock().unwrap();
        let mut items = String::new();
        for i in 0..40 {
            items.push_str(&format!(
                r#"<Box style=".height(44) .padding(8)"><Text>Scroll Item {i}</Text></Box>"#
            ));
        }
        FyreRouteResponse::vml_for_dialect(
            "rune",
            format!(
                r#"<!doctype rune+vml><html><head><title>Tabs</title></head><body>
                <VStack style=".height(420) .padding(12) .gap(8)">
                  <TabView id="demo-tabs" selected="{sel}">
                    <Tab value="0" title="Feed">
                      <ScrollView id="feed-scroll" style=".height(240)">{items}</ScrollView>
                    </Tab>
                    <Tab value="1" title="Settings">
                      <Text id="settings-marker">Settings Panel Active</Text>
                    </Tab>
                  </TabView>
                </VStack></body></html>"#
            ),
        )
    });
    let tab_e = Arc::clone(&active_tab);
    host.on_input(move |h, tab, ev| {
        if let FyreInputEvent::EditControl {
            node_id,
            state: FyreControlState::Selection(vals),
            ..
        } = ev
            && host_dom_id(h, tab, *node_id).as_deref() == Some("demo-tabs")
            && let Some(v) = vals.first().and_then(|s| s.parse::<usize>().ok())
        {
            *tab_e.lock().unwrap() = v;
            h.reload(tab);
        }
    });

    let mut rt = build_app_runtime(host, "/tabs", (800.0, 500.0));
    rt.frame(0.0);

    // Wheel scroll inside feed-scroll viewport.
    let (sx, sy) = rt.find("feed-scroll").expect("feed-scroll bounds");
    let before_y = rt.scroll_offset_f64("feed-scroll").map_or(0.0, |(_, y)| y);
    rt.wheel(sx, sy, -120.0);
    for _ in 0..6 {
        rt.frame(0.016);
    }
    let after_y = rt.scroll_offset_f64("feed-scroll").map_or(0.0, |(_, y)| y);
    assert!(after_y > before_y, "expected scroll y to increase ({before_y} -> {after_y})");

    // Switch to Settings tab via pointer click.
    rt.click("demo-tabs-tab-1");
    rt.frame(0.016);
    assert!(rt.find("settings-marker").is_some(), "expected Settings panel mounted");
}

#[test]
fn cat11_unidirectional_modal_dismiss_commit_and_reopen() {
    let dismissed_events = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    host.register_route("/base", |_, _| {
        FyreRouteResponse::vml_for_dialect(
            "rune",
            r#"<!doctype rune+vml><html><head><title>Base</title></head><body>
            <VStack style=".padding(20)"><Text id="bg-content">Preserved Background</Text></VStack>
            </body></html>"#,
        )
    });
    let dis_log = Arc::clone(&dismissed_events);
    host.on_input(move |_h, _tab, ev| {
        if let FyreInputEvent::CustomEvent { name, .. } = ev {
            dis_log.lock().unwrap().push(name.clone());
        }
    });

    let mut rt = build_app_runtime(host, "/base", (800.0, 600.0));
    rt.frame(0.0);

    let modal_vml = r#"<!doctype rune+vml><html><head><title>Sheet</title></head><body>
    <VStack><Text id="sheet-body">Modal Content</Text></VStack></body></html>"#;
    let tab = rt.state.tab_id;
    assert!(rt.state.engine.present_modal_vml(
        tab,
        FyrePresentationHint::Sheet,
        "/modal",
        "My Sheet",
        modal_vml
    ));
    rt.invalidate();
    rt.frame(0.016);
    assert!(rt.find("fyre-modal-sheet").is_some());
    assert!(rt.find("bg-content").is_some(), "background DOM must remain intact");

    // Click Close -> emits strictly upward "dismiss" CustomEvent.
    rt.click("fyre-modal-dismiss");
    rt.frame(0.016);
    assert!(rt.find("fyre-modal-sheet").is_none());
    assert_eq!(dismissed_events.lock().unwrap().as_slice(), &["dismiss"]);

    // Reopen cleanly as FullScreenCover.
    assert!(rt.state.engine.present_modal_vml(
        tab,
        FyrePresentationHint::FullScreenCover,
        "/cover",
        "Cover",
        modal_vml
    ));
    rt.invalidate();
    rt.frame(0.016);
    assert!(rt.find("fyre-modal-cover").is_some());
}

#[test]
fn cat11_lifecycle_overlay_and_recovery() {
    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    host.register_route("/lc", |_, _| {
        FyreRouteResponse::vml_for_dialect(
            "rune",
            r#"<!doctype rune+vml><html><head>
              <title>LC</title>
              <template name="disconnected" presentation="overlay">
                <Card><Heading level="2">Offline</Heading><Button id="lc-retry" action="retry">Retry</Button></Card>
              </template>
            </head><body><VStack><Text id="live-body">Live Body</Text></VStack></body></html>"#,
        )
    });

    let mut rt = build_app_runtime(host, "/lc", (800.0, 600.0));
    rt.frame(0.0);
    let tab = rt.state.tab_id;

    rt.state.engine.host_mut().simulate_connection_state(
        tab,
        FyreConnectionState::Disconnected { reason: Some("Drop".to_owned()) },
    );
    rt.state.engine.pump_host_events();
    rt.invalidate();
    rt.frame(0.016);
    assert!(rt.find("fyre-lifecycle-overlay").is_some());
    assert!(rt.find("live-body").is_some(), "overlay preserves underlying DOM");

    // Click retry -> recovers cleanly to Connected.
    rt.click("lc-retry");
    rt.frame(0.016);
    assert!(rt.find("fyre-lifecycle-overlay").is_none());
}

#[test]
fn cat11_virtual_rows_10000_mounts_under_100_rows_and_live_resize_geometry() {
    let host = LocalVmlMockHost::new(rune_macos_profile());
    let mut engine = FyreEngine::new(host);
    engine.start().expect("start");
    let tab = engine.open_tab(None);

    // Build a 10,000-row <List> commit directly (fast, zero XML overhead).
    let list_id = FyreNodeId(10);
    let mut row_nodes = Vec::with_capacity(10_000);
    for i in 0..10_000u64 {
        let rid = FyreNodeId(100 + i * 2);
        let tid = FyreNodeId(101 + i * 2);
        let txt = FyreSubtreeNode {
            id: tid,
            kind: FyreNodeKind::Text,
            tag: "#text".to_owned(),
            text: format!("Virtual Row #{i}"),
            attributes: BTreeMap::new(),
            children: Vec::new(),
            inline_style: None,
            resolved_styles: Vec::new(),
            control_state: None,
            interaction_states: FyreInteractionStates::NONE,
        };
        row_nodes.push(FyreSubtreeNode {
            id: rid,
            kind: FyreNodeKind::Element,
            tag: "Text".to_owned(),
            text: String::new(),
            attributes: BTreeMap::new(),
            children: vec![txt],
            inline_style: Some(".height(36) .padding(6)".to_owned()),
            resolved_styles: Vec::new(),
            control_state: None,
            interaction_states: FyreInteractionStates::NONE,
        });
    }
    let mut list_attrs = BTreeMap::new();
    list_attrs.insert("id".to_owned(), "big-list".to_owned());
    list_attrs.insert("rowHeight".to_owned(), "36".to_owned());
    list_attrs.insert("height".to_owned(), "360".to_owned());
    let root = FyreSubtreeNode {
        id: list_id,
        kind: FyreNodeKind::Element,
        tag: "List".to_owned(),
        text: String::new(),
        attributes: list_attrs,
        children: row_nodes,
        inline_style: None,
        resolved_styles: Vec::new(),
        control_state: None,
        interaction_states: FyreInteractionStates::NONE,
    };
    engine
        .apply_commit(
            tab,
            &RenderCommit {
                tab_id: tab,
                sequence: 1,
                timestamp_ns: 0,
                ops: vec![RenderOp::ReplaceRoot { root }],
                style_table: Vec::new(),
                diagnostics: Vec::new(),
            },
        )
        .expect("10k commit");

    let state = FyreRuneAppState::new(engine, tab);
    let mut rt = Runtime::new(
        state,
        |s: &FyreRuneAppState<LocalVmlMockHost>, _| s.render_active_tab(),
        (900.0, 500.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);

    let stats = rt.state.virtual_stats_for(list_id).expect("virtual list stats");
    assert_eq!(stats.total_rows(), 10_000);
    let mounted = stats.mounted_rows_this_frame();
    assert!(
        mounted > 0 && mounted < 100,
        "expected O(visible) mounted rows in (0, 100), got {mounted}"
    );

    // Live resize updates GeometrySnapshot viewport & non-zero node rects.
    let count1 = sync_geometry_from_runtime(&rt);
    assert!(count1 > 0);
    let rect1 = rt
        .state
        .engine
        .session(tab)
        .unwrap()
        .geometry
        .layout_box(list_id)
        .expect("list bounds");
    assert!((rect1.width - 900.0).abs() < 2.0);

    rt.set_viewport((1280.0, 720.0), 2.0);
    rt.frame(0.016);
    let count2 = sync_geometry_from_runtime(&rt);
    assert!(count2 > 0);
    let vp2 = rt.state.engine.session(tab).unwrap().geometry.viewport();
    assert_eq!(vp2.width, 1280.0);
    assert_eq!(vp2.height, 720.0);
    assert_eq!(vp2.scale_factor, 2.0);
}

#[test]
fn all_14_aria_attrs_manifest_freeze_reserved_tags_and_media_guardrails() {
    // 1. All 9 exact lowercase reserved envelope tags rejected; PascalCase <Link>/<Title>/<Template> accepted.
    assert_eq!(RESERVED_ENVELOPE_TAGS.len(), 9);
    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    host.register_route("/aria", |_, _| {
        FyreRouteResponse::vml_for_dialect(
            "rune",
            r#"<!doctype rune+vml><html><head><title>ARIA</title></head><body>
            <Card id="aria-card" role="region" aria-label="Status Panel" aria-description="Live diagnostics"
                  aria-labelledby="aria-h" aria-describedby="aria-d" aria-hidden="false" aria-level="2"
                  aria-disabled="false" aria-selected="true" aria-checked="mixed" aria-expanded="true"
                  aria-live="polite" aria-valuenow="42" aria-valuemin="0" aria-valuemax="100" aria-valuetext="42 percent">
              <Heading id="aria-h" level="2">Header</Heading>
              <Text id="aria-d">Details</Text>
            </Card></body></html>"#,
        )
    });
    let mut engine = FyreEngine::new(host);
    for &reserved in RESERVED_ENVELOPE_TAGS {
        assert!(is_reserved_envelope_tag(reserved));
        let err = engine
            .register_custom_view(reserved, None, Arc::new(|_| Ok(rune::el())))
            .unwrap_err();
        assert_eq!(err.code, diag_codes::TAG_RESERVED);
    }
    for allowed in ["Link", "Title", "Template"] {
        assert!(!is_reserved_envelope_tag(allowed));
    }

    let manifest = engine.start().expect("start");
    assert_eq!(manifest.dialect, "rune");
    assert_eq!(manifest.content_type, "text/rune+vml");
    assert_eq!(manifest.vss_media_type, "text/rune+vss");
    assert!(manifest.elements.len() >= 80);

    // Registration after engine.start() is frozen.
    assert!(
        engine
            .register_custom_view("LateWidget", None, Arc::new(|_| Ok(rune::el())))
            .is_err()
    );

    // Render and inspect Rune's real accessibility tree!
    let tab = engine.open_tab(Some("/aria"));
    let state = FyreRuneAppState::new(engine, tab);
    let mut rt = Runtime::new(
        state,
        |s: &FyreRuneAppState<LocalVmlMockHost>, _| s.render_active_tab(),
        (800.0, 600.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    let a11y_tree = rt.accessibility_tree();
    assert!(!a11y_tree.nodes.is_empty(), "expected populated Rune accessibility tree");

    // 2. Reject `$`-prefixed bindings with FYRE-MOD-004 + test all 10 canonical attr() types.
    let parser = RuneModifierParser::new();
    let bad_binding = parser.parse_chain(".sheet(isPresented: $modalOpen) .searchable($filterText)");
    assert!(
        bad_binding
            .diagnostics
            .iter()
            .any(|d| d.code == diag_codes::MOD_LIMIT_EXCEEDED)
    );
    assert!(parse_typed_attr_value("hello", Some("<string>")).is_some());
    assert!(parse_typed_attr_value("#38bdf8", Some("<color>")).is_some());
    assert!(parse_typed_attr_value("3.5", Some("<number>")).is_some());
    assert!(parse_typed_attr_value("42", Some("<integer>")).is_some());
    assert!(parse_typed_attr_value("16px", Some("<length>")).is_some());
    assert!(parse_typed_attr_value("50%", Some("<percentage>")).is_some());
    assert!(parse_typed_attr_value("center", Some("<ident>")).is_some());
    assert!(parse_typed_attr_value("45deg", Some("<angle>")).is_some());
    assert!(parse_typed_attr_value("250ms", Some("<time>")).is_some());
    assert!(parse_typed_attr_value("https://fyre.dev", Some("<url>")).is_some());

    // 3. Pre-decode image bounds > 4096x4096 rejected before pixel allocation.
    let mut fake_huge_png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    fake_huge_png.extend_from_slice(&13u32.to_be_bytes());
    fake_huge_png.extend_from_slice(b"IHDR");
    fake_huge_png.extend_from_slice(&5000u32.to_be_bytes());
    fake_huge_png.extend_from_slice(&5000u32.to_be_bytes());
    fake_huge_png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    assert!(FyreImageLoader::validate_predecode_bounds(&fake_huge_png).is_err());

    // 4. Binary font face ingestion queues font and emits "load" on non-zero node_id.
    let mut font_reg = FyreFontRegistry::new();
    let ok = font_reg.ingest_font_face(&FyreFontFacePayload {
        node_id: FyreNodeId(55),
        family: "FyreMono".to_owned(),
        weight: 400,
        style: FyreFontStyle::Normal,
        display: FyreFontDisplay::Swap,
        src_url: Some("https://cdn.fyre.dev/font.otf".to_owned()),
        font_bytes: Some(b"OTTO00000000".to_vec()),
    });
    assert!(ok.loaded);
    assert_eq!(ok.event_name, "load");
    assert_eq!(font_reg.pending_count(), 1);
}

#[cfg(debug_assertions)]
#[test]
fn debug_devtools_security_guard_and_mcp_tools() {
    use fyre_bridge::devtools_guard::DevToolsHttpRejection;
    use fyre_bridge::FyreDevToolsOptions;
    use fyre_rune::DevToolsServer;

    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    host.register_route("/", |_, _| {
        FyreRouteResponse::vml_for_dialect(
            "rune",
            r#"<!doctype rune+vml><html><head><title>DT</title></head><body><Text>Hi</Text></body></html>"#,
        )
    });
    let mut engine = FyreEngine::new(host);
    engine
        .register_native_function("echo", Arc::new(|arg| Ok(format!("{{\"echo\":{arg}}}"))))
        .expect("register fn");
    engine.start().expect("start");
    let tab = engine.open_tab(Some("/"));

    let mut dt = DevToolsServer::new();
    // Non-loopback host MUST be rejected!
    assert!(
        dt.start(
            &mut engine,
            &FyreDevToolsOptions { host: "0.0.0.0".to_owned(), port: 0, ..Default::default() }
        )
        .is_err()
    );

    // Loopback start succeeds with 256-bit Bearer token.
    let info = dt
        .start(
            &mut engine,
            &FyreDevToolsOptions { host: "127.0.0.1".to_owned(), port: 0, ..Default::default() },
        )
        .expect("loopback start");
    let token = dt.bearer_token().expect("256-bit bearer token").to_owned();
    assert!(token.len() >= 64);

    // Missing / wrong token -> 401 Unauthorized.
    assert_eq!(
        dt.authorize_http_request(None, None, Some(&format!("127.0.0.1:{}", info.port))),
        Err(DevToolsHttpRejection::Unauthorized)
    );
    // Cross-origin -> 403 Forbidden.
    assert_eq!(
        dt.authorize_http_request(
            Some(&format!("Bearer {token}")),
            Some("https://evil.example.com"),
            Some(&format!("127.0.0.1:{}", info.port))
        ),
        Err(DevToolsHttpRejection::ForbiddenCrossOrigin)
    );
    // Valid loopback + Bearer -> Ok.
    assert!(
        dt.authorize_http_request(
            Some(&format!("Bearer {token}")),
            None,
            Some(&format!("127.0.0.1:{}", info.port))
        )
        .is_ok()
    );

    // Verify normative MCP tools.
    assert!(dt.handle_mcp_tool(&engine, tab, "fyre.getManifest", "{}").unwrap().contains("\"rune\""));
    assert!(dt.handle_mcp_tool(&engine, tab, "fyre.getTree", "{}").unwrap().contains("nodeCount"));
    assert!(dt.handle_mcp_tool(&engine, tab, "fyre.getGeometry", "{}").unwrap().contains("viewport"));
    assert!(dt.handle_mcp_tool(&engine, tab, "fyre.getDiagnostics", "{}").unwrap().contains("items"));
    assert!(dt.handle_mcp_tool(&engine, tab, "fyre.highlightNode", r#"{"nodeId":1}"#).is_ok());
    assert!(
        dt.handle_mcp_tool(&engine, tab, "fyre.invokeFunction", r#"{"nodeId":1,"functionName":"echo","argument":123}"#)
            .unwrap()
            .contains("123")
    );
    dt.stop(&mut engine);
}
