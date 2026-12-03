//! The player's render path must not allocate: a counting global allocator proves it for play, pause, seek, loop, gain and the end.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use weirdnet_audio_engine::{SinkConfig, WaveformPlayer};
use weirdnet_media::waveform::Waveform;

struct Counting;
// Counted per thread, so the test harness and other tests cannot add to a test's count.
thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

fn bump() {
    ALLOCS.with(|c| c.set(c.get() + 1));
}

fn count() -> usize {
    ALLOCS.with(Cell::get)
}

// SAFETY: forwards every call to the system allocator unchanged and only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        bump();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract, which `System` shares.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` and `layout` come from a matching `alloc` above, which used `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        bump();
        // SAFETY: as for `alloc` and `dealloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn render_does_not_allocate() {
    let w = Waveform::tone(48_000, 440.0, 1000, 0.5).unwrap();
    let cfg = SinkConfig::new(48_000, 2);
    let (mut player, control) = WaveformPlayer::new(w, &cfg).unwrap();
    let mut buf = vec![0.0f32; 2 * 256];
    let before = count();
    control.play();
    control.set_gain(0.7);
    control.set_looping(true);
    for _ in 0..20 {
        player.render(&mut buf);
    }
    control.seek(500);
    control.pause();
    player.render(&mut buf);
    control.set_looping(false);
    control.play();
    for _ in 0..10 {
        player.render(&mut buf);
    }
    assert!(control.is_finished());
    let after = count();
    assert_eq!(after, before, "the render path allocated {} times", after - before);
}

#[test]
fn scene_render_does_not_allocate() {
    use std::sync::Arc;
    use weirdnet_audio_engine::{Scene, SceneEvent, SceneRenderer};
    let sound = Waveform::tone(48_000, 220.0, 2_000, 0.5).unwrap();
    let events: Vec<SceneEvent> = (0..300u64).map(|i| SceneEvent::new(i * 37, 0).with_gain(0.3).with_gate(500)).collect();
    let scene = Arc::new(Scene::new(48_000, 2, vec![sound], events, 64).unwrap());
    let mut renderer = SceneRenderer::new(scene);
    let mut buf = vec![0.0f32; 2 * 256];
    let before = count();
    for _ in 0..60 {
        renderer.render(&mut buf);
    }
    renderer.seek(100);
    for _ in 0..10 {
        renderer.render(&mut buf);
    }
    let after = count();
    assert_eq!(after, before, "the scene render path allocated {} times", after - before);
}

#[test]
fn live_engine_render_does_not_allocate() {
    use std::sync::Arc;
    use weirdnet_audio_engine::{Command, EngineOptions, Scene, SceneEvent, engine};
    let sound = Waveform::tone(48_000, 220.0, 3_000, 0.5).unwrap();
    let make = |n: u64| {
        let events: Vec<SceneEvent> = (0..40u64).map(|i| SceneEvent::new(i * 211 + n, 0).with_gain(0.3).with_gate(400)).collect();
        Arc::new(Scene::new(48_000, 2, vec![sound.clone()], events, 64).unwrap().with_loop(10_000).unwrap())
    };
    let (a, b) = (make(0), make(7));
    let (control, mut audio) = engine(SinkConfig::new(48_000, 2), EngineOptions { dry_tap_frames: 100_000 }).unwrap();
    let mut buf = vec![0.0f32; 2 * 3000]; // more than one internal chunk
    let before = count();
    control.send(Command::SetScene(a.clone())).unwrap();
    control.send(Command::Play).unwrap();
    for i in 0..40u32 {
        control.send(Command::Press { sound: 0, gain: 0.5, gated: i % 2 == 0, tag: i }).unwrap();
        if i % 5 == 4 {
            control.send(Command::SetScene(if i % 10 == 4 { b.clone() } else { a.clone() })).unwrap();
        }
        if i % 7 == 0 {
            control.send(Command::Release { tag: i }).unwrap();
        }
        audio.render(&mut buf);
        let mut dry = [0.0f32; 512];
        control.read_dry(&mut dry);
        while control.poll_event().is_some() {}
    }
    control.send(Command::Pause).unwrap();
    control.send(Command::Locate(123)).unwrap();
    control.send(Command::Panic).unwrap();
    audio.render(&mut buf);
    let after = count();
    assert_eq!(after, before, "the live engine allocated {} times", after - before);
}

#[test]
fn router_render_does_not_allocate() {
    use weirdnet_audio_engine::router::{DEVICE, Route, router};
    let (mut c, mut a) = router(SinkConfig::new(48_000, 2));
    c.add_source("a", Box::new(|out: &mut [f32]| out.fill(0.3))).unwrap();
    let input = c.add_input("in", 4096).unwrap();
    let tap = c.add_tap("rec", 8192).unwrap();
    c.add_bus("bus/in", "bus/out").unwrap();
    c.set_routes(vec![Route::new("a", "bus/in"), Route::new("in", "bus/in"), Route::new("bus/out", DEVICE), Route::new("bus/out", "rec")]).unwrap();
    c.set_limit(DEVICE, Some(-3.0)).unwrap();
    c.set_solo("a", true).unwrap();
    let mut buf = vec![0.0f32; 2 * 256];
    input.push(&[0.2; 2048]);
    let mut sink = vec![0.0f32; 8192];
    // the first render takes the queued changes and hands the old plans back
    a.render(&mut buf);
    let before = count();
    for _ in 0..40 {
        a.render(&mut buf);
    }
    let after = count();
    tap.read(&mut sink);
    assert_eq!(after, before, "the router's render allocated {} times", after - before);
    // a change arriving mid-run is taken without allocating on the audio side either
    c.set_muted("a", true).unwrap();
    let before = count();
    a.render(&mut buf);
    assert_eq!(count(), before);
}
