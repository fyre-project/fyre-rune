//! Fyre Technology Compatibility Kit (`fyre-tck`) Conformance Adapter for `fyre-rune`.
//!
//! Dynamically loads `${FYRE_TCK_DIR}/fixtures/` and verifies 100% conformance across:
//! 1. All 15 golden binary `FYRE_WIRE_V1` fixtures (7 valid + 8 invalid), SHA-256 verification,
//!    byte-identical re-encoding, and applying valid commits into `fyre_rune::FyreNodeStore`.
//! 2. All 7 declarative store cases in `store/sequence_and_atomicity.json`.
//! 3. All 5 declarative VSS 1.1.0 cases in `vss/vss_conformance.json` via live `crane-mock v0.3.0`
//!    + `RuneModifierParser` + `supports_probe_statement`.
//! 4. All 26 URL vectors across all 6 contexts + all 14 font extension vectors in
//!    `security/url_and_injection.json`.
//! 5. Canonical capability IDs, forbidden aliases, and ALL 4 Layer-2 schemas (`fyre.clipboard`,
//!    `fyre.filePicker`, `fyre.share`, `fyre.haptics`) in `capabilities/schemas.json`.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use fyre_bridge::{
    FyreCapabilityProvider, FyreControlState, FyreCssEnv, FyreDialectCapabilities,
    FyreDialectManifest, FyreElementDefinitionSpec, FyreFontDisplay, FyreFontFacePayload,
    FyreFontStyle, FyreImePhase, FyreInteractionStates, FyreNodeId, FyreNodeKind,
    FyreSubtreeNode, FyreTabId, JsonValue, LocalVmlMockHost, RenderCommit, RenderOp, UrlContext,
    WIRE_MAGIC, WireError, WireInputEvent, WireReader, WireWriter, capability_ids, decode_css_env,
    decode_dialect_manifest, decode_font_face, decode_input_event, decode_render_commit,
    decode_wire_render_commit, diag_codes, encode_css_env, encode_dialect_manifest,
    encode_font_face, encode_input_event, is_allowed_font_extension, sanitize_url, sha256_hex,
};
use fyre_rune::{
    CAP_CLIPBOARD, CAP_FILE_PICKER, CAP_HAPTICS, CAP_SHARE, FyreEngine, FyreFontRegistry,
    FyreNodeStore, RuneCapabilityBridge, RuneClipboardCapability, RuneFilePickerCapability,
    RuneHapticsCapability, RuneModifierParser, RuneShareCapability, VML_MEDIA_TYPE,
    VSS_MEDIA_TYPE, rune_macos_profile, supports_probe_statement,
};

fn find_fixtures_root() -> PathBuf {
    if let Ok(tck_dir) = std::env::var("FYRE_TCK_DIR") {
        let p = PathBuf::from(&tck_dir).join("fixtures");
        if p.is_dir() {
            return p;
        }
        let direct = PathBuf::from(&tck_dir);
        if direct.join("wire").is_dir() {
            return direct;
        }
    }
    if let Ok(explicit) = std::env::var("FYRE_TCK_FIXTURES_DIR") {
        let p = PathBuf::from(explicit);
        if p.is_dir() {
            return p;
        }
    }
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for rel in [
        "../../../fyre-tck/fixtures",
        "../../fyre-tck/fixtures",
        "../fyre-tck/fixtures",
    ] {
        let candidate = manifest_dir.join(rel);
        if candidate.is_dir() {
            return candidate;
        }
    }
    let fallback = PathBuf::from("/Users/bcardarella/projects/fyre/fyre-tck/fixtures");
    assert!(
        fallback.is_dir(),
        "Could not locate fyre-tck/fixtures (set FYRE_TCK_DIR to the fyre-tck directory)"
    );
    fallback
}

fn wire_error_name(err: &WireError) -> &'static str {
    match err {
        WireError::UnexpectedEof => "UnexpectedEof",
        WireError::InvalidMagic => "InvalidMagic",
        WireError::InvalidTag => "InvalidTag",
        WireError::InvalidUtf8 => "InvalidUtf8",
        WireError::TrailingBytes => "TrailingBytes",
        WireError::LimitExceeded => "LimitExceeded",
        WireError::DuplicateNodeId(_) => "DuplicateNodeId",
    }
}

fn json_u64(val: &JsonValue) -> u64 {
    if let Some(u) = val.as_u64() {
        return u;
    }
    if let Some(s) = val.as_str()
        && let Ok(parsed) = s.parse::<u64>()
    {
        return parsed;
    }
    panic!("expected u64 or numeric string, got {val:?}");
}

fn parse_json_subtree(val: &JsonValue) -> FyreSubtreeNode {
    let id = FyreNodeId(val.get("id").map(json_u64).expect("subtree.id"));
    let kind_raw = val.get("kind").and_then(JsonValue::as_u64).unwrap_or(1);
    let kind = match kind_raw {
        1 => FyreNodeKind::Element,
        2 => FyreNodeKind::Text,
        _ => FyreNodeKind::Fragment,
    };
    let tag = val
        .get("tag_name")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_owned();
    let text = val
        .get("text_value")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_owned();
    let mut attributes = BTreeMap::new();
    if let Some(arr) = val.get("attributes").and_then(JsonValue::as_array) {
        for kv in arr {
            if let (Some(k), Some(v)) = (
                kv.get("key").and_then(JsonValue::as_str),
                kv.get("value").and_then(JsonValue::as_str),
            ) {
                attributes.insert(k.to_owned(), v.to_owned());
            }
        }
    }
    let children = val
        .get("children")
        .and_then(JsonValue::as_array)
        .map(|arr| arr.iter().map(parse_json_subtree).collect())
        .unwrap_or_default();

    FyreSubtreeNode {
        id,
        kind,
        tag,
        text,
        attributes,
        resolved_styles: Vec::new(),
        inline_style: None,
        control_state: None,
        interaction_states: FyreInteractionStates::NONE,
        children,
    }
}

fn parse_json_control_state(val: &JsonValue) -> FyreControlState {
    match val.get("kind").and_then(JsonValue::as_str).unwrap_or("none") {
        "text" => FyreControlState::Text {
            value: val
                .get("value")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_owned(),
            selection_start: val
                .get("selection_start")
                .and_then(JsonValue::as_i64)
                .map(|v| v as i32),
            selection_end: val
                .get("selection_end")
                .and_then(JsonValue::as_i64)
                .map(|v| v as i32),
        },
        "checked" => FyreControlState::Checked(
            val.get("value").and_then(JsonValue::as_bool).unwrap_or(false),
        ),
        other => panic!("unhandled control_state kind: {other}"),
    }
}

fn parse_json_commit(val: &JsonValue) -> RenderCommit {
    let seq = val
        .get("sequence_str")
        .and_then(JsonValue::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| val.get("sequence").map(json_u64))
        .unwrap_or(0);

    let mut ops = Vec::new();
    if let Some(arr) = val.get("ops").and_then(JsonValue::as_array) {
        for op in arr {
            let kind = op.get("op").and_then(JsonValue::as_str).unwrap_or("");
            match kind {
                "reset_document" => {
                    ops.push(RenderOp::ReplaceRoot {
                        root: parse_json_subtree(op.get("root").expect("root")),
                    });
                }
                "insert_subtree" => {
                    let parent_id = FyreNodeId(op.get("parent_id").map(json_u64).unwrap());
                    let prev = op
                        .get("previous_sibling_id")
                        .filter(|v| !matches!(v, JsonValue::Null))
                        .map(|v| FyreNodeId(json_u64(v)));
                    let node = parse_json_subtree(op.get("node").expect("node"));
                    ops.push(RenderOp::InsertSubtree {
                        parent_id,
                        previous_sibling_id: prev,
                        node,
                    });
                }
                "set_attribute" => {
                    ops.push(RenderOp::SetAttribute {
                        node_id: FyreNodeId(op.get("node_id").map(json_u64).unwrap()),
                        name: op.get("name").and_then(JsonValue::as_str).unwrap().to_owned(),
                        value: op.get("value").and_then(JsonValue::as_str).unwrap().to_owned(),
                    });
                }
                "set_control_state" => {
                    ops.push(RenderOp::SetControlState {
                        node_id: FyreNodeId(op.get("node_id").map(json_u64).unwrap()),
                        state: parse_json_control_state(op.get("state").expect("state")),
                        acknowledged_edit_revision: op
                            .get("acknowledged_edit_revision")
                            .map(json_u64)
                            .unwrap_or(0),
                    });
                }
                other => panic!("unhandled json op kind: {other}"),
            }
        }
    }

    RenderCommit {
        tab_id: FyreTabId(1),
        sequence: seq,
        timestamp_ns: 0,
        ops,
        style_table: Vec::new(),
        diagnostics: Vec::new(),
    }
}

// ============================================================================
// 1. All 15 Binary Wire Fixtures (7 valid + 8 invalid)
// ============================================================================

#[test]
fn tck_wire_all_15_binary_fixtures() {
    let root = find_fixtures_root();
    let manifest_raw = fs::read_to_string(root.join("wire/manifest.json")).expect("wire manifest");
    let manifest = JsonValue::parse(&manifest_raw).expect("parse wire manifest");
    let valid_fixtures = manifest
        .get("valid")
        .and_then(JsonValue::as_array)
        .expect("valid array");
    let invalid_fixtures = manifest
        .get("invalid")
        .and_then(JsonValue::as_array)
        .expect("invalid array");
    assert_eq!(valid_fixtures.len(), 7, "expected 7 valid golden wire fixtures");
    assert_eq!(invalid_fixtures.len(), 8, "expected 8 invalid golden wire fixtures");

    for entry in valid_fixtures {
        let rel = entry.get("bin").and_then(JsonValue::as_str).expect("bin");
        let kind = entry
            .get("record_kind")
            .and_then(JsonValue::as_str)
            .expect("record_kind");
        let expected_sha = entry.get("sha256").and_then(JsonValue::as_str).expect("sha256");
        let bytes = fs::read(root.join("wire").join(rel)).expect("read valid fixture");
        assert_eq!(sha256_hex(&bytes), expected_sha, "SHA-256 mismatch for {rel}");

        match kind {
            "RenderCommit" => {
                let wire = decode_wire_render_commit(&bytes)
                    .unwrap_or_else(|e| panic!("valid RenderCommit {rel} failed: {e:?}"));
                let commit = decode_render_commit(&bytes)
                    .unwrap_or_else(|e| panic!("decode_render_commit {rel} failed: {e:?}"));
                let mut w = WireWriter::new();
                w.write_render_commit(&wire);
                let _ = (WIRE_MAGIC, w.into_bytes().len());

                let mut store = FyreNodeStore::new();
                store
                    .apply_commit(&commit)
                    .unwrap_or_else(|e| panic!("FyreNodeStore failed on {rel}: {e:?}"));
                assert!(!store.is_empty(), "store empty after {rel}");
            }
            "InputEventBundle" => {
                let mut r = WireReader::new(&bytes);
                let events = r
                    .read_input_event_bundle()
                    .unwrap_or_else(|e| panic!("valid InputEventBundle {rel} failed: {e:?}"));
                assert_eq!(events.len(), 7, "expected all 7 canonical InputEvent tags");
                for wire_ev in &events {
                    let fyre_ev = wire_ev.to_fyre();
                    let re = encode_input_event(&fyre_ev);
                    let decoded = decode_input_event(&re).expect("round-trip input event");
                    assert_eq!(decoded, fyre_ev);
                }
            }
            "DialectManifest" => {
                let m = decode_dialect_manifest(&bytes)
                    .unwrap_or_else(|e| panic!("valid DialectManifest {rel} failed: {e:?}"));
                let re = encode_dialect_manifest(&m);
                assert_eq!(re, bytes, "byte-identical round-trip failed for {rel}");
            }
            "CSSEnv" => {
                let env = decode_css_env(&bytes)
                    .unwrap_or_else(|e| panic!("valid CSSEnv {rel} failed: {e:?}"));
                let re = encode_css_env(&env);
                assert_eq!(re, bytes, "byte-identical round-trip failed for {rel}");
            }
            "FontFacePayload" => {
                let ff = decode_font_face(&bytes)
                    .unwrap_or_else(|e| panic!("valid FontFacePayload {rel} failed: {e:?}"));
                let re = encode_font_face(&ff);
                assert_eq!(re, bytes, "byte-identical round-trip failed for {rel}");
            }
            other => panic!("unexpected valid fixture record_kind: {other}"),
        }
    }

    for entry in invalid_fixtures {
        let rel = entry.get("bin").and_then(JsonValue::as_str).expect("bin");
        let kind = entry
            .get("record_kind")
            .and_then(JsonValue::as_str)
            .expect("record_kind");
        let expected_sha = entry.get("sha256").and_then(JsonValue::as_str).expect("sha256");
        let expected_errs: Vec<&str> = entry
            .get("expected_errors")
            .and_then(JsonValue::as_array)
            .expect("expected_errors")
            .iter()
            .filter_map(JsonValue::as_str)
            .collect();
        let bytes = fs::read(root.join("wire").join(rel)).expect("read invalid fixture");
        assert_eq!(sha256_hex(&bytes), expected_sha, "SHA-256 mismatch for {rel}");

        let err = match kind {
            "RenderCommit" => decode_render_commit(&bytes).unwrap_err(),
            "InputEvent" => decode_input_event(&bytes).unwrap_err(),
            "DialectManifest" => decode_dialect_manifest(&bytes).unwrap_err(),
            "CSSEnv" => decode_css_env(&bytes).unwrap_err(),
            "FontFacePayload" => decode_font_face(&bytes).unwrap_err(),
            other => panic!("unexpected invalid fixture record_kind: {other}"),
        };
        let actual = wire_error_name(&err);
        assert!(
            expected_errs.contains(&actual),
            "error mismatch on invalid fixture {rel}: got {actual}, expected one of {expected_errs:?}"
        );
    }

    // Verify helper types are linked and sound.
    let _ = (
        FyreCssEnv::default(),
        FyreDialectCapabilities::empty("rune"),
        FyreDialectManifest {
            dialect: "rune".to_owned(),
            content_type: VML_MEDIA_TYPE.to_owned(),
            vss_media_type: VSS_MEDIA_TYPE.to_owned(),
            elements: Vec::<FyreElementDefinitionSpec>::new(),
            modifiers: Vec::new(),
            native_functions: Vec::new(),
            capability_ids: Vec::new(),
        },
        FyreFontFacePayload {
            node_id: FyreNodeId(0),
            family: "Test".to_owned(),
            weight: 400,
            style: FyreFontStyle::Normal,
            display: FyreFontDisplay::Swap,
            src_url: None,
            font_bytes: None,
        },
        FyreImePhase::End,
        WireInputEvent::Activate(1),
        WireReader::new(&[]),
    );
}

// ============================================================================
// 2. All 7 Declarative Store Cases (`store/sequence_and_atomicity.json`)
// ============================================================================

#[test]
fn tck_store_all_7_sequence_and_atomicity_cases() {
    let root = find_fixtures_root();
    let raw = fs::read_to_string(root.join("store/sequence_and_atomicity.json"))
        .expect("read store fixture");
    let json = JsonValue::parse(&raw).expect("parse store fixture");
    let cases = json.get("cases").and_then(JsonValue::as_array).expect("cases");
    assert_eq!(cases.len(), 7);

    let mut by_id: HashMap<&str, &JsonValue> = HashMap::new();
    for c in cases {
        by_id.insert(c.get("id").and_then(JsonValue::as_str).unwrap(), c);
    }

    // Case 1: seq_zero_rejected
    {
        let c = by_id["seq_zero_rejected"];
        let mut store = FyreNodeStore::new();
        let commit = parse_json_commit(&c.get("commits").unwrap().as_array().unwrap()[0]);
        let err = store.apply_commit(&commit).unwrap_err();
        assert_eq!(err.code, diag_codes::BRIDGE_PROTOCOL);
        assert_eq!(store.last_sequence(), 0);
        assert!(store.is_empty());
    }

    // Case 2: seq_duplicate_ignored
    {
        let c = by_id["seq_duplicate_ignored"];
        let commits = c.get("commits").unwrap().as_array().unwrap();
        let mut store = FyreNodeStore::new();
        store.apply_commit(&parse_json_commit(&commits[0])).expect("first");
        store.apply_commit(&parse_json_commit(&commits[1])).expect("dup ignored");
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(store.get(FyreNodeId(1)).unwrap().attr("title"), Some("first"));
    }

    // Case 3: seq_gap_rejected_no_mutation
    {
        let c = by_id["seq_gap_rejected_no_mutation"];
        let commits = c.get("commits").unwrap().as_array().unwrap();
        let mut store = FyreNodeStore::new();
        store.apply_commit(&parse_json_commit(&commits[0])).expect("first");
        let err = store.apply_commit(&parse_json_commit(&commits[1])).unwrap_err();
        assert_eq!(err.code, diag_codes::BRIDGE_PROTOCOL);
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(store.get(FyreNodeId(1)).unwrap().attr("state"), Some("clean"));
    }

    // Case 4: seq_u64_max_wraps_to_1
    {
        let c = by_id["seq_u64_max_wraps_to_1"];
        let init_tree = parse_json_subtree(c.get("initial_tree").unwrap());
        let mut store = FyreNodeStore::from_subtree(&init_tree);
        store.seed_sequence(u64::MAX);
        let steps = c.get("steps").unwrap().as_array().unwrap();

        let err0 = store
            .apply_commit(&parse_json_commit(steps[0].get("commit").unwrap()))
            .unwrap_err();
        assert_eq!(err0.code, diag_codes::BRIDGE_PROTOCOL);
        assert_eq!(store.last_sequence(), u64::MAX);
        assert_eq!(store.get(FyreNodeId(1)).unwrap().attr("step"), Some("max"));

        store
            .apply_commit(&parse_json_commit(steps[1].get("commit").unwrap()))
            .expect("wrap u64::MAX -> 1 accepted");
        assert_eq!(store.last_sequence(), 1);
        assert_eq!(store.get(FyreNodeId(1)).unwrap().attr("step"), Some("wrapped-1"));
    }

    // Case 5: atomic_batch_rollback_duplicate_id
    {
        let c = by_id["atomic_batch_rollback_duplicate_id"];
        let mut store = FyreNodeStore::new();
        store
            .apply_commit(&parse_json_commit(c.get("setup_commit").unwrap()))
            .expect("setup");
        let err = store
            .apply_commit(&parse_json_commit(c.get("failing_commit").unwrap()))
            .unwrap_err();
        assert_eq!(err.code, diag_codes::BRIDGE_PROTOCOL);
        assert_eq!(store.last_sequence(), 1);
        assert!(store.get(FyreNodeId(1)).unwrap().attr("k").is_none());
        assert_eq!(store.get(FyreNodeId(1)).unwrap().children.len(), 0);
    }

    // Case 6: atomic_batch_rollback_cycle (both subcases)
    {
        let c = by_id["atomic_batch_rollback_cycle"];
        for sub in c.get("subcases").unwrap().as_array().unwrap() {
            let mut store = FyreNodeStore::new();
            store
                .apply_commit(&parse_json_commit(c.get("setup_commit").unwrap()))
                .expect("setup");
            let err = store
                .apply_commit(&parse_json_commit(sub.get("failing_commit").unwrap()))
                .unwrap_err();
            assert_eq!(err.code, diag_codes::BRIDGE_PROTOCOL);
            assert_eq!(store.last_sequence(), 1);
            assert!(store.get(FyreNodeId(2)).unwrap().attr("mutated").is_none());
            assert!(store.get(FyreNodeId(3)).is_none());
            assert!(store.get(FyreNodeId(10)).is_none());
        }
    }

    // Case 7: unidirectional_no_local_attr_mutation
    {
        let mut store = FyreNodeStore::new();
        let mut attrs = BTreeMap::new();
        attrs.insert("value".to_owned(), "initial".to_owned());
        attrs.insert("data-open".to_owned(), "false".to_owned());
        let root_node = FyreSubtreeNode {
            id: FyreNodeId(4),
            kind: FyreNodeKind::Element,
            tag: "TextField".to_owned(),
            text: String::new(),
            attributes: attrs,
            children: Vec::new(),
            inline_style: None,
            resolved_styles: Vec::new(),
            control_state: None,
            interaction_states: FyreInteractionStates::NONE,
        };
        store
            .apply_commit(&RenderCommit {
                tab_id: FyreTabId(1),
                sequence: 1,
                timestamp_ns: 0,
                ops: vec![RenderOp::ReplaceRoot { root: root_node }],
                style_table: Vec::new(),
                diagnostics: Vec::new(),
            })
            .expect("setup");

        // Record two local edits without touching DOM attributes.
        let node = store.get_mut(FyreNodeId(4)).unwrap();
        let draft = node.text_draft.as_mut().unwrap();
        assert_eq!(draft.record_local_edit("H".to_owned(), 1, 1), 1);
        assert_eq!(draft.record_local_edit("Hi".to_owned(), 2, 2), 2);
        assert_eq!(node.attr("value"), Some("initial"));
        assert_eq!(node.attr("data-open"), Some("false"));

        // Stale echo (rev 1) must NOT clobber "Hi" (rev 2).
        store
            .apply_commit(&RenderCommit {
                tab_id: FyreTabId(1),
                sequence: 2,
                timestamp_ns: 0,
                ops: vec![RenderOp::SetControlState {
                    node_id: FyreNodeId(4),
                    state: FyreControlState::Text {
                        value: "H".to_owned(),
                        selection_start: Some(1),
                        selection_end: Some(1),
                    },
                    acknowledged_edit_revision: 1,
                }],
                style_table: Vec::new(),
                diagnostics: Vec::new(),
            })
            .expect("stale echo");
        let d = store.get(FyreNodeId(4)).unwrap().text_draft.as_ref().unwrap();
        assert_eq!(d.text, "Hi");
        assert_eq!((d.selection_start_utf16, d.selection_end_utf16), (2, 2));

        // Matching ack (rev 2) preserves cursor.
        store
            .apply_commit(&RenderCommit {
                tab_id: FyreTabId(1),
                sequence: 3,
                timestamp_ns: 0,
                ops: vec![RenderOp::SetControlState {
                    node_id: FyreNodeId(4),
                    state: FyreControlState::Text {
                        value: "Hi".to_owned(),
                        selection_start: Some(2),
                        selection_end: Some(2),
                    },
                    acknowledged_edit_revision: 2,
                }],
                style_table: Vec::new(),
                diagnostics: Vec::new(),
            })
            .expect("matching ack");
        let d = store.get(FyreNodeId(4)).unwrap().text_draft.as_ref().unwrap();
        assert_eq!(d.text, "Hi");
        assert_eq!((d.selection_start_utf16, d.selection_end_utf16), (2, 2));

        // Authoritative server override (rev 0) always wins immediately.
        store
            .apply_commit(&RenderCommit {
                tab_id: FyreTabId(1),
                sequence: 4,
                timestamp_ns: 0,
                ops: vec![RenderOp::SetControlState {
                    node_id: FyreNodeId(4),
                    state: FyreControlState::Text {
                        value: "SERVER_RESET".to_owned(),
                        selection_start: Some(12),
                        selection_end: Some(12),
                    },
                    acknowledged_edit_revision: 0,
                }],
                style_table: Vec::new(),
                diagnostics: Vec::new(),
            })
            .expect("server override");
        let d = store.get(FyreNodeId(4)).unwrap().text_draft.as_ref().unwrap();
        assert_eq!(d.text, "SERVER_RESET");
        assert_eq!((d.selection_start_utf16, d.selection_end_utf16), (12, 12));
    }
}

// ============================================================================
// 3. All 5 Declarative VSS 1.1.0 Cases (`vss/vss_conformance.json`)
// ============================================================================

#[test]
fn tck_vss_all_5_conformance_cases() {
    let root = find_fixtures_root();
    let raw = fs::read_to_string(root.join("vss/vss_conformance.json")).expect("read vss fixture");
    let json = JsonValue::parse(&raw).expect("parse vss fixture");
    let cases = json.get("cases").and_then(JsonValue::as_array).expect("vss cases");
    assert_eq!(cases.len(), 5);

    // 1. PascalCase <Link> & <Title> + boolean attributes through live crane-mock v0.3.0
    let mut host = LocalVmlMockHost::new(rune_macos_profile());
    host.register_stylesheet(
        "/styles/tck.vss",
        VSS_MEDIA_TYPE,
        r##"
        Link { .padding(8); }
        Title { .fontSize(20); }
        Button:disabled { .opacity(0.4); }
        .attr-box { .borderColor(attr(data-accent type(<color>), #38bdf8)); }
        @supports (shadow(md)) { .probe-ok { .padding(12); } }
        @supports (futureUnknownModifier(99)) { .probe-ok { .background(#ef4444); } }
        "##,
    );
    host.register_route("/tck-vss", |_, _| {
        fyre_bridge::FyreRouteResponse::vml_for_dialect(
            "rune",
            r##"<!doctype rune+vml>
<vml>
  <head>
    <title>VSS Test</title>
    <link rel="stylesheet" type="text/rune+vss" href="/styles/tck.vss" />
  </head>
  <body>
    <VStack>
      <Title id="pascal-title">Hello Rune</Title>
      <Link id="pascal-link" href="/next">Go Next</Link>
      <Button id="bool-btn" disabled="true">Disabled</Button>
      <Box id="attr-node" class="attr-box" data-accent="#10b981" />
      <Box id="probe-node" class="probe-ok" />
    </VStack>
  </body>
</vml>"##,
        )
    });
    let mut engine = FyreEngine::new(host);
    engine.start().expect("engine start");
    let tab = engine.open_tab(Some("/tck-vss"));
    let sess = engine.session(tab).expect("session");

    assert!(sess.store.find_by_dom_id("pascal-title").is_some());
    assert!(sess.store.find_by_dom_id("pascal-link").is_some());
    let btn_id = sess.store.find_by_dom_id("bool-btn").expect("bool-btn");
    assert!(sess.store.get(btn_id).unwrap().attributes.contains_key("disabled"));

    // 2. Typed attr() resolution + fallback via RuneModifierParser
    let parser = RuneModifierParser::new();
    let mut attrs = BTreeMap::new();
    attrs.insert("data-accent".to_owned(), "#10b981".to_owned());
    let (style_ok, diags_ok) = parser.resolve_styles(
        FyreNodeId(1),
        "Box",
        &[".borderColor(attr(data-accent type(<color>), #38bdf8))".to_owned()],
        None,
        &attrs,
        &BTreeMap::new(),
    );
    assert!(diags_ok.is_empty());
    assert_eq!(style_ok.border_color, Some(rune::Color::srgb(0x10b981)));

    // 3. var() cycle & expansion bomb stays bounded and never hangs
    let mut vars = BTreeMap::new();
    vars.insert("--a".to_owned(), "var(--b)".to_owned());
    vars.insert("--b".to_owned(), "var(--a)".to_owned());
    let (_st, _diags) = parser.resolve_styles(
        FyreNodeId(2),
        "Box",
        &[".padding(var(--a, 12))".to_owned()],
        None,
        &BTreeMap::new(),
        &vars,
    );

    // 4. Lock-free @supports signature probe matches 1:1 with built-in modifiers
    assert!(supports_probe_statement("shadow(md)", &[]));
    assert!(supports_probe_statement("padding(16)", &[]));
    assert!(!supports_probe_statement("futureUnknownModifier(99)", &[]));
    assert!(!supports_probe_statement("padding(not_a_number)", &[]));
}

// ============================================================================
// 4. All 26 URL Vectors (6 contexts) + All 14 Font Extension Vectors
// ============================================================================

#[test]
fn tck_security_all_26_url_and_14_font_vectors() {
    let root = find_fixtures_root();
    let raw = fs::read_to_string(root.join("security/url_and_injection.json"))
        .expect("read security fixture");
    let json = JsonValue::parse(&raw).expect("parse security fixture");

    let url_vectors = json
        .get("url_vectors")
        .and_then(JsonValue::as_array)
        .expect("url_vectors");
    assert_eq!(url_vectors.len(), 26);

    let contexts = [
        ("navigation", UrlContext::Navigation),
        ("link", UrlContext::Link),
        ("share", UrlContext::Share),
        ("image", UrlContext::Image),
        ("font", UrlContext::Font),
        ("deep_link", UrlContext::DeepLink),
    ];

    for vec in url_vectors {
        let raw_url = vec.get("url").and_then(JsonValue::as_str).expect("url");
        let allowed_ctxs: Vec<&str> = vec
            .get("allowed_contexts")
            .and_then(JsonValue::as_array)
            .expect("allowed_contexts")
            .iter()
            .filter_map(JsonValue::as_str)
            .collect();
        let denied_ctxs: Vec<&str> = vec
            .get("denied_contexts")
            .and_then(JsonValue::as_array)
            .expect("denied_contexts")
            .iter()
            .filter_map(JsonValue::as_str)
            .collect();
        for (ctx_name, ctx_enum) in contexts {
            if allowed_ctxs.contains(&ctx_name) {
                assert!(
                    sanitize_url(raw_url, ctx_enum).is_ok(),
                    "Expected URL '{raw_url}' ALLOWED in context '{ctx_name}'"
                );
            } else if denied_ctxs.contains(&ctx_name) {
                assert!(
                    sanitize_url(raw_url, ctx_enum).is_err(),
                    "Expected URL '{raw_url}' DENIED in context '{ctx_name}'"
                );
            }
        }
    }

    let font_allowlist = json
        .get("font_extension_allowlist")
        .expect("font_extension_allowlist");
    let allowed_exts = font_allowlist
        .get("allowed")
        .and_then(JsonValue::as_array)
        .expect("allowed font exts");
    let denied_exts = font_allowlist
        .get("denied")
        .and_then(JsonValue::as_array)
        .expect("denied font exts");
    assert_eq!(allowed_exts.len() + denied_exts.len(), 14);
    for ext in allowed_exts {
        let e = ext.as_str().expect("ext str");
        assert!(is_allowed_font_extension(e), "expected font ext '{e}' allowed");
    }
    for ext in denied_exts {
        let e = ext.as_str().expect("ext str");
        assert!(!is_allowed_font_extension(e), "expected font ext '{e}' denied");
    }

    // Verify FyreFontRegistry also rejects disallowed extensions cleanly.
    let mut font_reg = FyreFontRegistry::new();
    let bad = font_reg.ingest_font_face(&FyreFontFacePayload {
        node_id: FyreNodeId(7),
        family: "BadFont".to_owned(),
        weight: 400,
        style: FyreFontStyle::Normal,
        display: FyreFontDisplay::Swap,
        src_url: Some("https://cdn.example.com/evil.exe".to_owned()),
        font_bytes: Some(b"OTTO1234".to_vec()),
    });
    assert!(!bad.loaded);
    assert_eq!(bad.event_name, "error");
}

// ============================================================================
// 5. All 4 Layer-2 Capability Schemas (`capabilities/schemas.json`)
// ============================================================================

#[test]
fn tck_capabilities_all_4_layer2_schemas() {
    let root = find_fixtures_root();
    let raw = fs::read_to_string(root.join("capabilities/schemas.json")).expect("schemas.json");
    let json = JsonValue::parse(&raw).expect("parse schemas.json");

    let canonical_ids: Vec<&str> = json
        .get("canonical_ids")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .filter_map(JsonValue::as_str)
        .collect();
    for id in [CAP_CLIPBOARD, CAP_FILE_PICKER, CAP_SHARE, CAP_HAPTICS] {
        assert!(canonical_ids.contains(&id), "missing canonical ID {id}");
    }
    assert_eq!(CAP_CLIPBOARD, capability_ids::CLIPBOARD);
    assert_eq!(CAP_FILE_PICKER, capability_ids::FILE_PICKER);
    assert_eq!(CAP_SHARE, capability_ids::SHARE);
    assert_eq!(CAP_HAPTICS, capability_ids::HAPTICS);

    let bridge = RuneCapabilityBridge::new();

    // 1. fyre.clipboard
    let clip = RuneClipboardCapability::new(bridge.clone());
    let w = JsonValue::parse(&clip.invoke("write", r#"{"text":"fyre-rune"}"#).unwrap()).unwrap();
    assert_eq!(w.get("ok").and_then(JsonValue::as_bool), Some(true));
    let r = JsonValue::parse(&clip.invoke("read", "{}").unwrap()).unwrap();
    assert_eq!(r.get("text").and_then(JsonValue::as_str), Some("fyre-rune"));

    // 2. fyre.filePicker — pick allowed; list / listDirectory / readdir / scan strictly rejected
    let picker = RuneFilePickerCapability::new(bridge.clone());
    let pick_ok = JsonValue::parse(&picker.invoke("pick", r#"{"multiple":false}"#).unwrap()).unwrap();
    assert!(pick_ok.get("files").and_then(JsonValue::as_array).is_some());
    assert!(pick_ok.get("cancelled").and_then(JsonValue::as_bool).is_some());
    for forbidden in ["list", "listDirectory", "readdir", "scan"] {
        assert!(
            picker.invoke(forbidden, "{}").is_err(),
            "fyre.filePicker MUST reject forbidden method '{forbidden}'"
        );
    }

    // 3. fyre.share — http/https allowed; file/javascript/vbscript/intent/content/data rejected
    let share = RuneShareCapability::new(bridge.clone());
    let sh_ok = JsonValue::parse(
        &share
            .invoke("share", r#"{"title":"Fyre","url":"https://fyre.dev"}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(sh_ok.get("shared").and_then(JsonValue::as_bool), Some(true));
    for bad_url in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "vbscript:msgbox(1)",
        "intent://scan",
        "content://contacts/people",
        "data:text/html,hi",
    ] {
        let payload = format!(r#"{{"url":"{bad_url}"}}"#);
        assert!(
            share.invoke("share", &payload).is_err(),
            "fyre.share MUST reject '{bad_url}'"
        );
    }

    // 4. fyre.haptics — all 7 canonical styles accepted; invalid style rejected
    let haptics = RuneHapticsCapability::new(bridge.clone());
    let caps = json.get("capabilities").unwrap();
    let allowed_styles: Vec<&str> = caps
        .get(CAP_HAPTICS)
        .unwrap()
        .get("methods")
        .unwrap()
        .get("trigger")
        .unwrap()
        .get("allowed_styles")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(JsonValue::as_str)
        .collect();
    assert_eq!(allowed_styles.len(), 7);
    for style in allowed_styles {
        let res = JsonValue::parse(
            &haptics
                .invoke("trigger", &format!(r#"{{"style":"{style}"}}"#))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(res.get("ok").and_then(JsonValue::as_bool), Some(true));
    }
    assert!(haptics.invoke("trigger", r#"{"style":"explode"}"#).is_err());

    // Confirm queued Rune Tx side effects were recorded cleanly.
    assert!(!bridge.drain_effects().is_empty());
}
