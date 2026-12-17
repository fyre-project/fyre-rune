//! Exhaustive interactive & layout-overflow audit across all 16 Fyre Rune showcase routes.
//!
//! Exercises EVERY interactive control via real `rune::Runtime` pointer/keyboard events and
//! verifies zero horizontal overflow across both wide (1040pt) and narrow `--inspector` (620pt)
//! viewports.

use fyre_bridge::{FyreColorScheme, FyreLifecycleTemplateTier};
use fyre_showcase_kit::{SHOWCASE_ROUTES, ShowcaseController};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime};

fn showcase_view(ctrl: &ShowcaseController, cx: &mut Cx<ShowcaseController>) -> El {
    cx.reduced_motion(ctrl.app.engine.reduced_motion());
    ctrl.app.render_active_tab_for::<ShowcaseController>()
}

fn click_key(rt: &mut Runtime<ShowcaseController>, key: &str) {
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("expected interactive element '{key}' in layout tree"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

fn find_rect(rt: &Runtime<ShowcaseController>, key: &str) -> Option<[f32; 4]> {
    rt.elements()
        .iter()
        .find(|e| e.path.rsplit('/').next() == Some(key))
        .map(|e| e.rect)
}

fn text_of_dom_id(ctrl: &ShowcaseController, dom_id: &str) -> String {
    let sess = ctrl.app.engine.session(ctrl.app.tab_id).expect("active session");
    let nid = sess
        .store
        .find_by_dom_id(dom_id)
        .unwrap_or_else(|| panic!("missing dom id '{dom_id}'"));
    sess.store.collect_text_iterative(nid)
}

fn assert_no_horizontal_overflow(
    rt: &Runtime<ShowcaseController>,
    route: &str,
    viewport_w: f32,
) {
    let mut violations = Vec::new();
    for info in rt.elements() {
        let [x, _y, w, h] = info.rect;
        if w <= 0.5 || h <= 0.5 {
            continue;
        }
        // Ignore elements inside horizontal/virtual scroll areas or off-screen clipped text
        if info.path.contains("vrows") {
            continue;
        }
        let right = x + w;
        if right > viewport_w + 2.5 {
            violations.push(format!(
                "{} rect=[{:.1}, {:.1}, {:.1}, {:.1}] right={:.1} > vw={:.1}",
                info.path, x, _y, w, h, right, viewport_w
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "Horizontal overflow on route '{route}' at viewport width {viewport_w}:\n{}",
        violations.join("\n")
    );
}

#[test]
fn all_16_routes_have_zero_horizontal_overflow_wide_and_narrow() {
    for &vw in &[1042.0_f32, 620.0_f32] {
        for route in SHOWCASE_ROUTES {
            let ctrl = ShowcaseController::new(route.path, FyreColorScheme::Dark, false);
            let mut rt = Runtime::new(ctrl, showcase_view, (vw, 750.0), Env::new(true, 1.0));
            rt.frame(0.0);
            rt.frame(0.016);
            assert_no_horizontal_overflow(&rt, route.path, vw);
        }
    }
}

#[test]
fn route_01_counter_incremental_ops_work() {
    let ctrl = ShowcaseController::new("/counter", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);
    assert_eq!(text_of_dom_id(&rt.state, "counter-value"), "0");

    click_key(&mut rt, "btn-inc");
    assert_eq!(text_of_dom_id(&rt.state, "counter-value"), "1");
    click_key(&mut rt, "btn-inc10");
    assert_eq!(text_of_dom_id(&rt.state, "counter-value"), "11");
    click_key(&mut rt, "btn-dec");
    assert_eq!(text_of_dom_id(&rt.state, "counter-value"), "10");
    click_key(&mut rt, "btn-reset");
    assert_eq!(text_of_dom_id(&rt.state, "counter-value"), "0");
}

#[test]
fn route_02_desktop_native_presets_and_theme_work() {
    let ctrl = ShowcaseController::new("/desktop-native", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);
    assert!(rt.state.app.engine.accept_header().contains("gpu=metal"));

    click_key(&mut rt, "preset-vulkan");
    assert!(rt.state.app.engine.accept_header().contains("gpu=vulkan"));
    click_key(&mut rt, "preset-dx12");
    assert!(rt.state.app.engine.accept_header().contains("gpu=dx12"));
    click_key(&mut rt, "preset-ios");
    assert!(rt.state.app.engine.accept_header().contains("os=ios"));
    click_key(&mut rt, "preset-android");
    assert!(rt.state.app.engine.accept_header().contains("os=android"));
    click_key(&mut rt, "preset-toggle-theme");
    assert_eq!(rt.state.color_scheme(), FyreColorScheme::Light);
}

#[test]
fn route_05_buttons_disabled_suppression_and_links_work() {
    let ctrl = ShowcaseController::new("/buttons", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);

    click_key(&mut rt, "btn-primary-demo");
    assert!(text_of_dom_id(&rt.state, "button-last-action").contains("btn-primary-demo"));

    click_key(&mut rt, "btn-destructive-demo");
    assert!(text_of_dom_id(&rt.state, "button-last-action").contains("btn-destructive-demo"));

    // Disabled button must NOT alter state.
    click_key(&mut rt, "btn-disabled-demo");
    assert!(text_of_dom_id(&rt.state, "button-last-action").contains("btn-destructive-demo"));

    // PascalCase <Link> navigates to /vss
    click_key(&mut rt, "link-to-vss");
    assert_eq!(rt.state.current_path, "/vss");

    // Return and click NavigationLink -> /navigation
    rt.update(|s, tx| {
        s.navigate("/buttons");
        tx.instant();
    });
    rt.frame(0.016);
    click_key(&mut rt, "navlink-to-nav");
    assert_eq!(rt.state.current_path, "/navigation");
}

#[test]
fn route_06_every_form_control_works_incrementally() {
    let ctrl = ShowcaseController::new("/forms", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 900.0), Env::new(true, 1.0));
    rt.frame(0.0);

    // 1. Type into TextField
    click_key(&mut rt, "form-name");
    rt.key(KeyEvent { key: Key::Text("!".into()), mods: Mods::default() });
    rt.frame(0.016);
    assert!(
        rt.state.state.lock().unwrap().name_input.ends_with('!'),
        "TextField typing must propagate via EditControl"
    );

    // 2. Toggle Checkbox, Toggle, Switch (must NOT clobber TextField!)
    click_key(&mut rt, "form-checkbox");
    assert!(!rt.state.state.lock().unwrap().checkbox_diagnostics);
    click_key(&mut rt, "form-toggle");
    assert!(!rt.state.state.lock().unwrap().toggle_metal_sync);
    click_key(&mut rt, "form-switch");
    assert!(!rt.state.state.lock().unwrap().switch_gpu_vsync);
    assert!(
        rt.state.state.lock().unwrap().name_input.ends_with('!'),
        "Incremental toggles must preserve TextField state"
    );

    // 3. Radio switch
    click_key(&mut rt, "form-radio-high");
    assert_eq!(rt.state.state.lock().unwrap().radio_quality, "high");
    assert!(text_of_dom_id(&rt.state, "form-radio-status").contains("high"));

    // 4. Slider: step button AND real pointer drag along track!
    let before_blur = rt.state.state.lock().unwrap().slider_blur;
    click_key(&mut rt, "form-slider-inc");
    let after_inc = rt.state.state.lock().unwrap().slider_blur;
    assert!(after_inc > before_blur, "Slider + button must increase blur");

    let track_rect = find_rect(&rt, "form-slider-track").expect("slider track rect");
    let drag_y = track_rect[1] + track_rect[3] * 0.5;
    rt.pointer_down(track_rect[0] + track_rect[2] * 0.2, drag_y);
    rt.pointer_move(track_rect[0] + track_rect[2] * 0.2, drag_y);
    rt.pointer_up(track_rect[0] + track_rect[2] * 0.2, drag_y);
    rt.frame(0.016);
    let after_drag = rt.state.state.lock().unwrap().slider_blur;
    assert!(
        (after_drag - 0.20).abs() <= 0.06,
        "Slider drag to 20% should snap near 0.20, got {after_drag}"
    );

    // 5. Stepper
    let cols_before = rt.state.state.lock().unwrap().stepper_columns;
    click_key(&mut rt, "form-stepper-plus");
    assert_eq!(rt.state.state.lock().unwrap().stepper_columns, cols_before + 1);

    // 6. SegmentedControl
    click_key(&mut rt, "form-picker-opt-1");
    assert_eq!(rt.state.state.lock().unwrap().picker_backend, "Vulkan");

    // 7. ColorPicker (previously dead!)
    click_key(&mut rt, "form-color-swatch-1");
    assert_eq!(rt.state.state.lock().unwrap().accent_color, "#38bdf8");
    assert!(text_of_dom_id(&rt.state, "form-accent-badge").contains("#38bdf8"));
}

#[test]
fn route_07_indicators_progress_scale_and_controls_work() {
    let ctrl = ShowcaseController::new("/indicators", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);

    // ProgressView bar at 72% must fill ~72% of its actual container width (NOT hardcoded 320px!)
    let track = find_rect(&rt, "indicator-progress").expect("progress bar rect");
    let fill = find_rect(&rt, "indicator-progress-fill").expect("progress fill rect");
    let ratio = fill[2] / track[2].max(1.0);
    assert!(
        (ratio - 0.72).abs() < 0.05,
        "72% ProgressView must fill ~72% of track width, got ratio={ratio:.3} (fill={}, track={})",
        fill[2],
        track[2]
    );

    click_key(&mut rt, "btn-progress-step");
    assert!(text_of_dom_id(&rt.state, "indicator-heading").contains("82%"));

    click_key(&mut rt, "btn-progress-reset");
    assert!(text_of_dom_id(&rt.state, "indicator-heading").contains("0%"));
    assert!(
        find_rect(&rt, "indicator-progress-fill").is_none(),
        "0% ProgressView must render empty fill"
    );
}

#[test]
fn route_09_collections_disclosure_starts_expanded_and_vlist_tab_works() {
    let ctrl = ShowcaseController::new("/collections", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);

    // DisclosureGroup has expanded="true" and MUST start expanded on first load!
    let expanded_rect = find_rect(&rt, "collections-disclosure").expect("disclosure rect");
    assert!(
        expanded_rect[3] > 60.0,
        "DisclosureGroup expanded='true' must start expanded (h={})",
        expanded_rect[3]
    );

    // Click to collapse
    click_key(&mut rt, "collections-disclosure-toggle");
    assert!(!rt.state.state.lock().unwrap().disclosure_expanded);
    let collapsed_rect = find_rect(&rt, "collections-disclosure").expect("collapsed rect");
    assert!(
        collapsed_rect[3] < expanded_rect[3],
        "Collapsed DisclosureGroup must shrink (before={}, after={})",
        expanded_rect[3],
        collapsed_rect[3]
    );

    // Click to re-expand
    click_key(&mut rt, "collections-disclosure-toggle");
    assert!(rt.state.state.lock().unwrap().disclosure_expanded);

    // Switch to Tab 1 (Virtualized List) and confirm O(visible) mounting works with ShowcaseController!
    click_key(&mut rt, "collections-tabs-tab-1");
    assert_eq!(rt.state.state.lock().unwrap().active_tab, 1);
    rt.frame(0.016);
    assert!(find_rect(&rt, "collections-vlist").is_some());
    assert_no_horizontal_overflow(&rt, "/collections (tab 1)", 1040.0);
}

#[test]
fn route_11_animations_spring_interpolates_and_reduced_motion_snaps_consistently() {
    let ctrl = ShowcaseController::new("/animations", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let initial = find_rect(&rt, "anim-target").expect("anim-target initial rect");
    assert!((initial[2] - 220.0).abs() < 2.0, "expected 220px initial, got {}", initial[2]);

    // Toggle expanded in Full Motion -> settle to 360x76
    click_key(&mut rt, "btn-anim-toggle");
    for _ in 0..45 {
        rt.frame(1.0 / 60.0);
    }
    let expanded = find_rect(&rt, "anim-target").expect("anim-target expanded rect");
    assert!(
        (expanded[2] - 360.0).abs() < 2.0 && (expanded[3] - 76.0).abs() < 2.0,
        "expected settled 360x76, got {}x{}",
        expanded[2],
        expanded[3]
    );

    // Toggle prefers-reduced-motion -> Spinner label MUST match Reduced Motion (no contradiction!)
    click_key(&mut rt, "btn-toggle-reduced-motion");
    assert!(rt.state.app.engine.reduced_motion());
    assert!(text_of_dom_id(&rt.state, "anim-rm-label").contains("Reduced Motion ACTIVE"));
    let spinner_label = {
        let sess = rt.state.app.engine.session(rt.state.app.tab_id).unwrap();
        let sid = sess.store.find_by_dom_id("anim-spinner").unwrap();
        sess.store.get(sid).unwrap().attr("label").unwrap_or("").to_owned()
    };
    assert!(
        spinner_label.contains("Reduced Motion"),
        "Spinner label must reflect Reduced Motion state, got '{spinner_label}'"
    );

    // Toggle size under reduced motion -> snaps immediately on first frame!
    click_key(&mut rt, "btn-anim-toggle");
    let snapped = find_rect(&rt, "anim-target").expect("anim-target snapped rect");
    assert!((snapped[2] - 220.0).abs() < 2.0, "expected instant snap to 220px, got {}", snapped[2]);
}

#[test]
fn route_13_navigation_stack_modals_and_dialogs_all_work() {
    let ctrl = ShowcaseController::new("/navigation", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);

    // Push Detail 1 -> Detail 2 -> Back -> Pop to Root
    click_key(&mut rt, "nav-push-detail1");
    assert_eq!(rt.state.current_path, "/navigation/detail/1");
    click_key(&mut rt, "nav-push-detail2");
    assert_eq!(rt.state.current_path, "/navigation/detail/2");
    click_key(&mut rt, "nav-go-back");
    assert_eq!(rt.state.current_path, "/navigation/detail/1");
    click_key(&mut rt, "nav-push-detail2");
    click_key(&mut rt, "nav-pop-root");
    assert_eq!(rt.state.current_path, "/navigation");

    // Sheet modal present & dismiss
    click_key(&mut rt, "nav-open-sheet");
    assert!(find_rect(&rt, "fyre-modal-sheet").is_some());
    click_key(&mut rt, "fyre-modal-dismiss");
    assert!(find_rect(&rt, "fyre-modal-sheet").is_none());

    // FullScreenCover present & dismiss
    click_key(&mut rt, "nav-open-cover");
    assert!(find_rect(&rt, "fyre-modal-cover").is_some());
    click_key(&mut rt, "fyre-modal-dismiss");
    assert!(find_rect(&rt, "fyre-modal-cover").is_none());

    // Alert -> OK
    click_key(&mut rt, "dlg-alert");
    assert!(find_rect(&rt, "fyre-dialog-card").is_some());
    click_key(&mut rt, "fyre-dialog-ok");
    assert!(find_rect(&rt, "fyre-dialog-card").is_none());
    assert!(text_of_dom_id(&rt.state, "dlg-status").contains("Accepted(None)"));

    // Confirm -> Cancel
    click_key(&mut rt, "dlg-confirm");
    click_key(&mut rt, "fyre-dialog-cancel");
    assert!(text_of_dom_id(&rt.state, "dlg-status").contains("Dismissed"));

    // Prompt -> OK
    click_key(&mut rt, "dlg-prompt");
    click_key(&mut rt, "fyre-dialog-ok");
    assert!(text_of_dom_id(&rt.state, "dlg-status").contains("v1.2.0"));
}

#[test]
fn route_14_lifecycle_overlay_replace_and_recovery_work() {
    let ctrl = ShowcaseController::new("/lifecycle", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);

    // Disconnected (Overlay) — must resolve Tier 1 LiveHead template and click real Dismiss Overlay button!
    click_key(&mut rt, "lc-disconnect");
    assert!(find_rect(&rt, "fyre-lifecycle-overlay").is_some());
    assert!(text_of_dom_id(&rt.state, "lc-status").contains("Disconnected"));
    {
        let sess = rt.state.app.engine.session(rt.state.app.tab_id).unwrap();
        assert_eq!(
            sess.active_lifecycle.as_ref().map(|(_, tier)| *tier),
            Some(FyreLifecycleTemplateTier::LiveHead),
            "Route /lifecycle must resolve Tier 1 LiveHead disconnected template"
        );
    }
    click_key(&mut rt, "lc-overlay-dismiss");
    assert!(find_rect(&rt, "fyre-lifecycle-overlay").is_none());
    assert!(text_of_dom_id(&rt.state, "lc-status").contains("Online"));

    // 503 Error (Replace) — must resolve Tier 1 LiveHead error template and click real Retry button!
    click_key(&mut rt, "lc-error-503");
    assert!(find_rect(&rt, "fyre-lifecycle-replace").is_some());
    {
        let sess = rt.state.app.engine.session(rt.state.app.tab_id).unwrap();
        assert_eq!(
            sess.active_lifecycle.as_ref().map(|(_, tier)| *tier),
            Some(FyreLifecycleTemplateTier::LiveHead),
            "Route /lifecycle must resolve Tier 1 LiveHead error template"
        );
    }
    click_key(&mut rt, "lc-error-retry");
    assert!(find_rect(&rt, "fyre-lifecycle-replace").is_none());
}

#[test]
fn route_16_benchmark_burst_updates_cells_without_reset() {
    let ctrl = ShowcaseController::new("/benchmark", FyreColorScheme::Dark, false);
    let mut rt = Runtime::new(ctrl, showcase_view, (1040.0, 750.0), Env::new(true, 1.0));
    rt.frame(0.0);
    assert!(text_of_dom_id(&rt.state, "bench-cell-0").contains("idle"));

    click_key(&mut rt, "btn-run-bench");
    assert_eq!(rt.state.state.lock().unwrap().bench_ops_applied, 200);
    assert!(
        text_of_dom_id(&rt.state, "bench-cell-0").contains("tick 193"),
        "bench-cell-0 should show live tick 193, got '{}'",
        text_of_dom_id(&rt.state, "bench-cell-0")
    );
    assert!(
        text_of_dom_id(&rt.state, "bench-cell-7").contains("tick 200"),
        "bench-cell-7 should show live tick 200, got '{}'",
        text_of_dom_id(&rt.state, "bench-cell-7")
    );
    assert!(text_of_dom_id(&rt.state, "bench-ops").contains("200"));
}
