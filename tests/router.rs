//! The router: fan-out and fan-in sum deterministically, buses chain, loops are refused, mute, solo, limiter, inputs and taps.

use weirdnet_audio_engine::SinkConfig;
use weirdnet_audio_engine::router::{DEVICE, EndpointKind, Route, RouterError, router};

fn constant(v: f32) -> weirdnet_audio_engine::RenderFn {
    Box::new(move |out: &mut [f32]| out.fill(v))
}

/// A ramp that keeps counting across blocks, so a source rendered twice in one block would show.
fn counter() -> weirdnet_audio_engine::RenderFn {
    let mut n = 0u32;
    Box::new(move |out: &mut [f32]| {
        for x in out {
            *x = (n % 1000) as f32 / 1000.0;
            n += 1;
        }
    })
}

#[test]
fn fan_in_sums_with_gains_and_fan_out_feeds_every_destination() {
    let (mut c, mut a) = router(SinkConfig::new(48_000, 2));
    c.add_source("a", constant(0.1)).unwrap();
    c.add_source("b", constant(0.2)).unwrap();
    let tap = c.add_tap("rec", 4096).unwrap();
    c.set_routes(vec![Route::new("a", DEVICE), Route::new("b", DEVICE).gain_db(-6.0206), Route::new("a", "rec"), Route::new("b", "rec")]).unwrap();
    let mut out = vec![0.0f32; 2 * 300];
    a.render(&mut out);
    assert!(out.iter().all(|x| (x - 0.2).abs() < 1e-5), "{}", out[0]);
    let mut rec = vec![0.0f32; 2 * 300];
    assert_eq!(tap.read(&mut rec), 600);
    assert!(rec.iter().all(|x| (x - 0.3).abs() < 1e-6));
    assert!((c.level(DEVICE).unwrap() - 0.2).abs() < 1e-5);
}

#[test]
fn the_same_routes_mix_the_same_bytes_whatever_order_they_were_given_in() {
    let render = |routes: Vec<Route>| {
        let (mut c, mut a) = router(SinkConfig::new(48_000, 1));
        for id in ["s3", "s1", "s2"] {
            c.add_source(id, counter()).unwrap();
        }
        c.set_routes(routes).unwrap();
        let mut out = vec![0.0f32; 5000];
        a.render(&mut out);
        out.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
    };
    let r = |f: &str, g: f32| Route::new(f, DEVICE).gain_db(g);
    let one = render(vec![r("s1", -3.0), r("s2", -7.0), r("s3", 1.5)]);
    let two = render(vec![r("s3", 1.5), r("s1", -3.0), r("s2", -7.0)]);
    assert_eq!(one, two);
}

#[test]
fn buses_chain_and_a_loop_between_buses_is_refused() {
    let (mut c, mut a) = router(SinkConfig::new(48_000, 1));
    c.add_source("drums", constant(0.25)).unwrap();
    c.add_bus("strip/in", "strip/out").unwrap();
    c.add_bus("master/in", "master/out").unwrap();
    assert_eq!(c.kind("strip/out"), Some(EndpointKind::BusOut));
    // given out of order on purpose: the master is mixed after the strip that feeds it
    c.set_routes(vec![Route::new("master/out", DEVICE), Route::new("strip/out", "master/in").gain_db(6.0206), Route::new("drums", "strip/in")])
        .unwrap();
    let mut out = vec![0.0f32; 64];
    a.render(&mut out);
    assert!((out[0] - 0.5).abs() < 1e-4, "{}", out[0]);
    let before = c.routes().to_vec();
    let err = c.connect(Route::new("master/out", "strip/in")).unwrap_err();
    assert!(matches!(err, RouterError::Cycle(_)), "{err}");
    assert!(matches!(c.connect(Route::new("strip/out", "strip/in")), Err(RouterError::Cycle(_))));
    assert_eq!(c.routes(), &before[..], "a refused change leaves the routes");
    assert!(matches!(c.connect(Route::new(DEVICE, "strip/in")), Err(RouterError::NotAnOutput(_))));
    assert!(matches!(c.connect(Route::new("drums", "strip/out")), Err(RouterError::NotAnInput(_))));
    assert!(matches!(c.connect(Route::new("nobody", DEVICE)), Err(RouterError::Unknown(_))));
    assert!(matches!(c.set_routes(vec![Route::new("drums", DEVICE), Route::new("drums", DEVICE)]), Err(RouterError::Duplicate(..))));
    // removing a bus takes its routes
    c.remove("strip/out").unwrap();
    assert!(c.kind("strip/in").is_none());
    assert_eq!(c.routes().len(), 1);
    a.render(&mut out);
    assert_eq!(out[0], 0.0);
    assert_eq!(c.remove(DEVICE), Err(RouterError::Device));
}

#[test]
fn mute_and_solo_work_per_destination() {
    let (mut c, mut a) = router(SinkConfig::new(48_000, 1));
    c.add_source("a", constant(0.1)).unwrap();
    c.add_source("b", constant(0.2)).unwrap();
    c.add_source("click", constant(0.4)).unwrap();
    let cue = c.add_tap("cue", 1024).unwrap();
    c.set_routes(vec![Route::new("a", DEVICE), Route::new("b", DEVICE), Route::new("click", "cue")]).unwrap();
    let mut out = vec![0.0f32; 16];
    let mut cue_buf = vec![0.0f32; 16];
    c.set_muted("a", true).unwrap();
    a.render(&mut out);
    assert!((out[0] - 0.2).abs() < 1e-6);
    c.set_muted("a", false).unwrap();
    c.set_solo("a", true).unwrap();
    a.render(&mut out);
    assert!((out[0] - 0.1).abs() < 1e-6, "only the soloed input at the device");
    cue.read(&mut cue_buf);
    cue.read(&mut cue_buf);
    assert!((cue_buf[0] - 0.4).abs() < 1e-6, "a destination with no soloed input is untouched");
    assert!(matches!(c.set_muted(DEVICE, true), Err(RouterError::NotAnOutput(_))));
}

#[test]
fn the_limiter_keeps_a_destination_under_its_ceiling_and_recovers() {
    let (mut c, mut a) = router(SinkConfig::new(48_000, 2));
    for i in 0..4 {
        c.add_source(&format!("s{i}"), constant(0.6)).unwrap();
    }
    c.set_routes((0..4).map(|i| Route::new(&format!("s{i}"), DEVICE)).collect()).unwrap();
    let mut out = vec![0.0f32; 2 * 1000];
    a.render(&mut out);
    assert!((out[0] - 2.4).abs() < 1e-5, "summing alone can clip");
    c.set_limit(DEVICE, Some(-1.0)).unwrap();
    a.render(&mut out);
    let ceiling = 10f32.powf(-1.0 / 20.0);
    assert!(out.iter().all(|x| x.abs() <= ceiling + 1e-6));
    assert!((out[1999] - ceiling).abs() < 1e-4);
    c.set_routes(vec![Route::new("s0", DEVICE).gain_db(-20.0)]).unwrap();
    for _ in 0..20 {
        a.render(&mut out);
    }
    assert!((out[0] - 0.06).abs() < 1e-3, "the gain comes back once the level drops: {}", out[0]);
}

#[test]
fn an_input_fed_from_another_thread_plays_and_missing_samples_are_silence() {
    let (mut c, mut a) = router(SinkConfig::new(48_000, 1));
    let input = c.add_input("remote", 4800).unwrap();
    c.connect(Route::new("remote", DEVICE)).unwrap();
    let feeder = {
        let input = input.clone();
        std::thread::spawn(move || input.push(&[0.5; 100]))
    };
    feeder.join().unwrap();
    let mut out = vec![0.0f32; 150];
    a.render(&mut out);
    assert!(out[..100].iter().all(|x| *x == 0.5) && out[100..].iter().all(|x| *x == 0.0));
    assert_eq!(input.lost(), 50);
    input.push(&vec![0.1; 6000]);
    assert_eq!(input.queued(), 4800, "a full input drops the oldest");
}

#[test]
fn many_endpoints_and_long_blocks() {
    let (mut c, mut a) = router(SinkConfig::new(48_000, 2));
    for i in 0..62 {
        c.add_source(&format!("s{i:02}"), constant(0.01)).unwrap();
    }
    c.add_bus("x/in", "x/out").unwrap(); // the 64th slot, with the device
    assert_eq!(c.add_source("one-more", constant(0.0)).unwrap_err(), RouterError::Full);
    c.set_routes((0..62).map(|i| Route::new(&format!("s{i:02}"), DEVICE)).collect()).unwrap();
    let mut out = vec![0.0f32; 2 * 5000]; // longer than one internal chunk
    a.render(&mut out);
    assert!(out.iter().all(|x| (x - 0.62).abs() < 1e-4));
    c.remove("s00").unwrap();
    c.add_source("again", constant(0.0)).unwrap();
    assert_eq!(c.frames(), 5000);
}
