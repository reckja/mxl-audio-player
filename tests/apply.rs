//! Apply at run time: outputs and NMOS senders appear and disappear without a
//! restart; ids follow the stable key. Needs libmxl:
//!
//! ```sh
//! LD_LIBRARY_PATH=/opt/mxl/lib cargo test --test apply -- --ignored
//! ```

use std::net::Ipv4Addr;
use std::sync::Arc;

use mxl_audio_player::engine::{Engine, EngineConfig};
use mxl_audio_player::mxlio::{self, domain, writer::WriterInstance};
use mxl_audio_player::outputs::{OutputDef, Outputs};
use mxl_nmos::{NodeImplementation, ResourceType, Settings};
use uuid::Uuid;

const COMMIT: usize = 240;

struct Rig {
    _root: tempfile::TempDir,
    dir: std::path::PathBuf,
    engine: Engine,
    node: mxl_nmos::Node,
    outputs: Outputs,
}

fn rig() -> Rig {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("player-test");
    let domain_id = Uuid::new_v5(&Uuid::NAMESPACE_URL, b"apply/domain");
    domain::ensure_output_domain(&dir, domain_id, "Test", 200_000_000).unwrap();
    let api = mxlio::load().expect("libmxl.so.1 must be loadable (LD_LIBRARY_PATH)");
    let instance = Arc::new(WriterInstance::new(api, &dir).unwrap());
    let engine = Engine::start(EngineConfig::default()).unwrap();
    let mut settings = Settings::new("Test", 0);
    settings.seed = Some("apply-test".into());
    settings.host = Some(Ipv4Addr::new(192, 0, 2, 10));
    let node = mxl_nmos::Node::new(
        settings,
        NodeImplementation::new(|_| Box::pin(async { Ok(()) })),
    )
    .unwrap();
    Outputs::insert_device(&node).unwrap();
    let outputs = Outputs::new(instance, domain_id, "apply-test", COMMIT);
    Rig {
        _root: root,
        dir,
        engine,
        node,
        outputs,
    }
}

fn def(key: &str, label: &str, channels: usize) -> OutputDef {
    OutputDef {
        player: None,
        kind: None,
        key: key.into(),
        label: label.into(),
        channels,
        ltc: None,
    }
}

fn flows(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".mxl-flow"))
        .collect();
    v.sort();
    v
}

fn sender_labels(node: &mxl_nmos::Node) -> Vec<String> {
    let mut v: Vec<String> = node
        .resources()
        .iter()
        .filter(|r| r["transport"] == "urn:x-nmos:transport:mxl")
        .filter_map(|r| r["label"].as_str().map(str::to_string))
        .collect();
    v.sort();
    v
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn apply_adds_removes_and_relabels_without_a_restart() {
    let mut r = rig();
    let a = def("p1/main", "Main", 6);
    let b = def("p1/click", "Click", 1);

    let report = r
        .outputs
        .apply(&mut r.engine, &r.node, &[a.clone(), b.clone()])
        .unwrap();
    assert_eq!(report.added.len(), 2);
    assert_eq!(flows(&r.dir).len(), 2);
    assert_eq!(sender_labels(&r.node), vec!["Click", "Main"]);
    let id_a = r.node.resource_id(ResourceType::Sender, "p1/main");

    // Same wanted list: nothing happens.
    let report = r
        .outputs
        .apply(&mut r.engine, &r.node, &[a.clone(), b.clone()])
        .unwrap();
    assert_eq!(report, Default::default());

    // Add one, drop one, relabel one. The key keeps its id.
    let c = def("p1/back", "Backing", 2);
    let a2 = def("p1/main", "Main Playback", 6);
    let report = r
        .outputs
        .apply(&mut r.engine, &r.node, &[a2.clone(), c.clone()])
        .unwrap();
    assert_eq!(report.added, vec!["p1/back"]);
    assert_eq!(report.removed, vec!["p1/click"]);
    assert_eq!(report.relabelled, vec!["p1/main"]);
    assert_eq!(flows(&r.dir).len(), 2, "flow of the removed output is gone");
    let removed_flow = format!(
        "{}.mxl-flow",
        mxlio::output_flow_id("apply-test", "p1/click")
    );
    assert!(!flows(&r.dir).contains(&removed_flow));
    assert_eq!(sender_labels(&r.node), vec!["Backing", "Main Playback"]);
    assert_eq!(r.node.resource_id(ResourceType::Sender, "p1/main"), id_a);

    r.outputs.release_all(&mut r.engine);
    assert!(flows(&r.dir).is_empty());
    r.engine.shutdown();
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn a_different_channel_count_needs_a_new_key_and_a_bad_list_changes_nothing() {
    let mut r = rig();
    r.outputs
        .apply(&mut r.engine, &r.node, &[def("p1/main", "Main", 6)])
        .unwrap();

    let e = r
        .outputs
        .apply(&mut r.engine, &r.node, &[def("p1/main", "Main", 2)])
        .unwrap_err();
    assert!(e.contains("needs a new key"), "{e}");
    for bad in [
        vec![def("P1", "x", 2)],
        vec![def("a", "x", 0)],
        vec![def("a", "x", 65)],
        vec![def("a", " ", 2)],
        vec![def("a", "x", 2), def("a", "y", 2)],
    ] {
        assert!(r.outputs.apply(&mut r.engine, &r.node, &bad).is_err());
    }
    // Nothing changed.
    assert_eq!(r.outputs.defs(), vec![def("p1/main", "Main", 6)]);
    assert_eq!(flows(&r.dir).len(), 1);

    // A new key with the other count works; the old key goes away.
    r.outputs
        .apply(&mut r.engine, &r.node, &[def("p1/main-2", "Main", 2)])
        .unwrap();
    assert_eq!(flows(&r.dir).len(), 1);
    assert_ne!(
        r.node.resource_id(ResourceType::Sender, "p1/main"),
        r.node.resource_id(ResourceType::Sender, "p1/main-2")
    );
    // A key that was removed never comes back with another count (the ids hang on the key),
    // also not after a restart (the used keys are in a file).
    let file = r.dir.join("output-keys.json");
    r.outputs.remember_keys_in(file.clone());
    r.outputs
        .apply(&mut r.engine, &r.node, &[def("p1/gone", "Gone", 1)])
        .unwrap();
    r.outputs
        .apply(&mut r.engine, &r.node, &[def("p1/main-2", "Main", 2)])
        .unwrap();
    let e = r
        .outputs
        .validate(&[def("p1/gone", "Gone", 8)])
        .unwrap_err();
    assert!(e.contains("use a new key"), "{e}");
    assert!(r.outputs.validate(&[def("p1/gone", "Gone", 1)]).is_ok());
    r.outputs.remember_keys_in(file);
    assert!(r.outputs.validate(&[def("p1/gone", "Gone", 8)]).is_err());
    r.outputs.release_all(&mut r.engine);
    r.engine.shutdown();
}
