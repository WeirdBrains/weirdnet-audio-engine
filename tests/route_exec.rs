//! The router as the local executor of a route graph (feature `route`).
#![cfg(feature = "route")]

use weirdnet_audio_engine::SinkConfig;
use weirdnet_audio_engine::router::router;
use weirdnet_audio_route::{ConnectOptions, Direction, Executor, Graph, PortFormat, PortId, PortInfo, RouteError};

fn port(node: &str, name: &str, dir: Direction) -> PortInfo {
    PortInfo::audio(node, name, dir, PortFormat::MONO)
}

#[test]
fn a_graph_drives_the_router_and_survives_its_records() {
    let mut g = Graph::new();
    for p in [
        port("dm1", "out", Direction::Out),
        port("dm2", "out", Direction::Out),
        port("mix", "in", Direction::In),
        port("mix", "out", Direction::Out),
        port("rec", "in", Direction::In),
        port("speakers", "in", Direction::In),
        port("far-away", "in", Direction::In),
    ] {
        g.add_port(p).unwrap();
    }
    g.set_sink(&weirdnet_audio_route::NodeId::new("rec"), true);
    let id = |s: &str| PortId::new(s);
    let opts = |db: f32| ConnectOptions { gain_db: db, enabled: true };
    g.connect(&id("dm1/out"), &id("mix/in"), opts(0.0)).unwrap();
    g.connect(&id("dm2/out"), &id("mix/in"), opts(-6.0206)).unwrap();
    g.connect(&id("mix/out"), &id("speakers/in"), opts(0.0)).unwrap();
    g.connect(&id("dm1/out"), &id("rec/in"), opts(0.0)).unwrap();
    g.connect(&id("dm2/out"), &id("rec/in"), opts(0.0)).unwrap();
    let remote = g.connect(&id("mix/out"), &id("far-away/in"), opts(0.0)).unwrap();
    let off = g.connect(&id("dm2/out"), &id("speakers/in"), ConnectOptions { gain_db: 0.0, enabled: false }).unwrap();

    let run = |g: &Graph| {
        let (mut c, mut a) = router(SinkConfig::new(48_000, 1));
        c.add_source("dm1/out", Box::new(|o: &mut [f32]| o.fill(0.25))).unwrap();
        c.add_source("dm2/out", Box::new(|o: &mut [f32]| o.fill(0.5))).unwrap();
        c.add_bus("mix/in", "mix/out").unwrap();
        let rec = c.add_tap("rec/in", 1024).unwrap();
        // the device endpoint is this node's speakers
        c.add_bus("speakers/in", "speakers/out").unwrap();
        c.connect(weirdnet_audio_engine::router::Route::new("speakers/out", weirdnet_audio_engine::router::DEVICE)).unwrap();
        c.apply(g).unwrap();
        assert!(c.routes().iter().any(|r| r.from == "speakers/out"), "the router's own wiring stays");
        c.apply(g).unwrap(); // applying again changes nothing
        let mut out = vec![0.0f32; 256];
        a.render(&mut out);
        let mut taken = vec![0.0f32; 256];
        rec.read(&mut taken);
        (out, taken, c.remote_connections().to_vec())
    };
    let (out, taken, skipped) = run(&g);
    assert!(out.iter().all(|x| (x - 0.5).abs() < 1e-4), "dm1 + dm2 at -6 dB: {}", out[0]);
    assert!(taken.iter().all(|x| (x - 0.75).abs() < 1e-6));
    assert_eq!(skipped, vec![remote.0.clone()], "the remote edge is left to a remote executor; the off one is not routed");
    assert!(!skipped.contains(&off.0));

    let back = Graph::from_records(g.to_records()).unwrap();
    let (out2, taken2, _) = run(&back);
    assert_eq!(out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), out2.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
    assert_eq!(taken, taken2);
}

#[test]
fn a_graph_the_router_cannot_play_is_refused_and_changes_nothing() {
    // The model allows an output into a source's node; the router has no such input and says so.
    let mut g = Graph::new();
    g.add_port(port("a", "out", Direction::Out)).unwrap();
    g.add_port(port("b", "in", Direction::In)).unwrap();
    g.connect(&PortId::new("a/out"), &PortId::new("b/in"), ConnectOptions::default()).unwrap();
    let (mut c, _a) = router(SinkConfig::new(48_000, 1));
    c.add_source("a/out", Box::new(|o: &mut [f32]| o.fill(0.1))).unwrap();
    c.add_source("b/in", Box::new(|o: &mut [f32]| o.fill(0.1))).unwrap();
    assert_eq!(c.apply(&g), Err(RouteError::WrongDirection));
    assert!(c.routes().is_empty());
}

#[test]
fn a_connection_the_graph_drops_is_unrouted_on_the_next_apply() {
    let mut g = Graph::new();
    g.add_port(port("a", "out", Direction::Out)).unwrap();
    g.add_port(port("t", "in", Direction::In)).unwrap();
    let id = g.connect(&PortId::new("a/out"), &PortId::new("t/in"), ConnectOptions::default()).unwrap();
    let (mut c, mut a) = router(SinkConfig::new(48_000, 1));
    c.add_source("a/out", Box::new(|o: &mut [f32]| o.fill(0.1))).unwrap();
    let tap = c.add_tap("t/in", 512).unwrap();
    c.apply(&g).unwrap();
    assert_eq!(c.routes().len(), 1);
    g.disconnect(&id).unwrap();
    c.apply(&g).unwrap();
    assert!(c.routes().is_empty());
    let mut out = vec![0.0f32; 64];
    a.render(&mut out);
    let mut t = vec![1.0f32; 64];
    tap.read(&mut t);
    assert!(t.iter().all(|x| *x == 0.0));
}
