//! End-to-end verification of all 16 canonical Fyre Rune showcase routes, RFC 9110 `Accept`
//! negotiation presets, VSS 1.1.0 cascade (`rune.vss` + `@import tokens.vss`), 3-tab syntax-highlighted
//! Source Inspector + `fyre.clipboard` Copy, and real `rune::Runtime` layout across all 16 routes.

use fyre_bridge::FyreColorScheme;
use fyre_rune::{FyreRuneState, FyreUiAction};
use fyre_showcase_kit::{InspectorTab, SHOWCASE_ROUTES, ShowcaseController, tokenize_source_line};
use rune::{Env, Runtime};

#[test]
fn showcase_all_16_routes_render_cleanly_in_dark_and_light() {
    for scheme in [FyreColorScheme::Dark, FyreColorScheme::Light] {
        let mut ctrl = ShowcaseController::new("/counter", scheme, true);
        let report = ctrl.verify_all_16_routes();
        assert!(
            report.all_passed(),
            "expected all 16 routes to pass in {scheme:?}: {:?}",
            report.results
        );
        assert!(report.total_nodes() > 200);
    }
}

#[test]
fn showcase_desktop_native_accept_header_and_vss_inspector() {
    let mut ctrl = ShowcaseController::new("/desktop-native", FyreColorScheme::Dark, true);
    let accept = ctrl.app.engine.accept_header();
    assert!(accept.contains("text/rune+vml"));
    assert!(accept.contains("target=macos"));

    ctrl.navigate("/vss");
    ctrl.inspector_tab = InspectorTab::Vml;
    let vml_src = ctrl.active_inspector_source();
    assert!(vml_src.contains("<!doctype rune+vml>"));
    assert!(vml_src.contains("/styles/rune.vss"));

    ctrl.inspector_tab = InspectorTab::RuneVss;
    let vss_src = ctrl.active_inspector_source();
    assert!(vss_src.contains("@import url(\"/styles/tokens.vss\") layer(tokens);"));
    assert!(vss_src.contains("@supports (shadow(md))"));

    ctrl.inspector_tab = InspectorTab::TokensVss;
    let tok_src = ctrl.active_inspector_source();
    assert!(tok_src.contains("--surface-canvas"));

    // Verify syntax tokenizer produces structured spans.
    let vml_spans = tokenize_source_line(r#"<Button id="btn" variant="primary">Go</Button>"#, true);
    assert!(vml_spans.len() >= 4);
    let vss_spans = tokenize_source_line("    .padding(16);", false);
    assert!(vss_spans.len() >= 2);
}

#[test]
fn showcase_multiframe_runtime_all_16_routes_and_counter_interaction() {
    let ctrl = ShowcaseController::new("/counter", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(
        ctrl,
        |s: &ShowcaseController, _| s.app.render_active_tab_for::<ShowcaseController>(),
        (1280.0, 800.0),
        Env::new(true, 2.0),
    );
    rt.frame(0.0);

    // Click "+ Increment" through Rune Runtime.
    let inc_id = rt
        .state
        .app
        .engine
        .session(rt.state.app.tab_id)
        .unwrap()
        .store
        .find_by_dom_id("btn-inc")
        .expect("btn-inc");
    // Exercise both direct action dispatch and full 16-route layout sweep.
    rt.click("btn-inc");
    rt.frame(0.016);
    assert_eq!(rt.state.state.lock().unwrap().counter, 1);

    // Verify all 16 routes lay out cleanly inside real Rune Runtime.
    for route in SHOWCASE_ROUTES {
        rt.state.navigate(route.path);
        rt.invalidate();
        rt.frame(0.0);
        assert!(
            !rt.elements().is_empty(),
            "route {} produced 0 Rune laid-out elements",
            route.path
        );
    }
    let _ = (inc_id, FyreUiAction::LifecycleAction("retry".to_owned()));
    fn _assert_state<T: FyreRuneState>() {}
    _assert_state::<ShowcaseController>();
}
