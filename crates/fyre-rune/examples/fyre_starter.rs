//! Minimal standalone Fyre Rune starter (~90 lines) proving clean Layer-2-only linkage
//! with ZERO Layer-3 privacy crates (`fyre-location`, `fyre-motion`, `fyre-notifications`)
//! and ZERO `fyre-showcase-kit` dependencies.
//!
//! Run interactively: `cargo run -p fyre-rune --example fyre_starter`
//! Headless check:    `cargo run -p fyre-rune --example fyre_starter -- --check`

use std::sync::{Arc, Mutex};

use fyre_bridge::{FyreHost, FyreInputEvent, FyreRouteResponse, LocalVmlMockHost};
use fyre_rune::{
    FyreEngine, FyreNodeStore, FyreRuneAppState, rune_macos_profile, sync_geometry_from_runtime,
};
use rune::{App, AppSpec, Env, Runtime};

fn counter_vml(count: i64) -> String {
    format!(
        r#"<!doctype rune+vml>
<vml>
  <head><title>Fyre Rune Starter</title></head>
  <body>
    <VStack style=".padding(24) .gap(14)">
      <Heading level="1">Fyre Rune Minimal Starter</Heading>
      <Text id="starter-count" style=".fontSize(28) .fontWeight(bold)">Count: {count}</Text>
      <HStack style=".gap(10)">
        <Button id="starter-inc" variant="primary">+ Increment</Button>
        <Button id="starter-reset" variant="secondary">Reset</Button>
      </HStack>
    </VStack>
  </body>
</vml>"#
    )
}

fn build_starter_state() -> FyreRuneAppState<LocalVmlMockHost> {
    let counter = Arc::new(Mutex::new(0i64));
    let mut host = LocalVmlMockHost::new(rune_macos_profile());

    let c_route = Arc::clone(&counter);
    host.register_route("/", move |_, _| {
        let count = *c_route.lock().unwrap();
        FyreRouteResponse::vml_for_dialect("rune", counter_vml(count))
    });

    let c_evt = Arc::clone(&counter);
    host.on_input(move |host_ref, tab_id, event| {
        if let FyreInputEvent::Activate { node_id } = event
            && let Some(snap) = host_ref.node_snapshot(tab_id)
            && let Some(dom_id) = FyreNodeStore::from_subtree(&snap)
                .get(*node_id)
                .and_then(|n| n.dom_id())
                .map(str::to_owned)
        {
            let mut guard = c_evt.lock().unwrap();
            match dom_id.as_str() {
                "starter-inc" => *guard += 1,
                "starter-reset" => *guard = 0,
                _ => return,
            }
            let next_vml = counter_vml(*guard);
            host_ref.load_vml(tab_id, "/", &next_vml);
        }
    });

    let mut engine = FyreEngine::new(host);
    engine.start().expect("engine start");
    let tab_id = engine.open_tab(Some("/"));
    let mut state = FyreRuneAppState::new(engine, tab_id);
    state.sync_text_edits_from_store();
    state
}

fn main() {
    let check_only = std::env::args().any(|a| a == "--check" || a == "--headless-check");
    if check_only {
        let mut rt = Runtime::new(
            build_starter_state(),
            |s: &FyreRuneAppState<LocalVmlMockHost>, _| s.render_active_tab(),
            (640.0, 400.0),
            Env::new(true, 2.0),
        );
        rt.frame(0.0);
        let tracked = sync_geometry_from_runtime(&rt);
        assert!(tracked > 0, "expected non-zero GeometrySnapshot bounds");
        rt.click("starter-inc");
        rt.frame(0.0);
        let sess = rt.state.engine.session(rt.state.tab_id).expect("session");
        let count_id = sess.store.find_by_dom_id("starter-count").expect("count node");
        assert_eq!(sess.store.collect_text_iterative(count_id), "Count: 1");
        println!("[PASS] fyre_starter headless check: {tracked} bounds tracked, count -> 1");
        return;
    }

    let mut spec = AppSpec::new(
        "Fyre Rune Starter",
        (640.0, 400.0),
        build_starter_state,
        |s: &FyreRuneAppState<LocalVmlMockHost>, _| s.render_active_tab(),
    );
    spec.min_size = Some((420.0, 280.0));
    App::new(spec).run();
}
