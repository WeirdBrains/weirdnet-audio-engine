//! The player's render path must not allocate: a counting global allocator proves it for play, pause, seek, loop, gain and the end.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use weirdnet_audio_engine::{SinkConfig, WaveformPlayer};
use weirdnet_media::waveform::Waveform;

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
/// The counter is global, so the tests take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

// SAFETY: forwards every call to the system allocator unchanged and only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract, which `System` shares.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` and `layout` come from a matching `alloc` above, which used `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: as for `alloc` and `dealloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn render_does_not_allocate() {
    let _turn = TURN.lock().unwrap();
    let w = Waveform::tone(48_000, 440.0, 1000, 0.5).unwrap();
    let cfg = SinkConfig::new(48_000, 2);
    let (mut player, control) = WaveformPlayer::new(w, &cfg).unwrap();
    let mut buf = vec![0.0f32; 2 * 256];
    let before = ALLOCS.load(Ordering::SeqCst);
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
    let after = ALLOCS.load(Ordering::SeqCst);
    assert_eq!(after, before, "the render path allocated {} times", after - before);
}

#[test]
fn scene_render_does_not_allocate() {
    let _turn = TURN.lock().unwrap();
    use std::sync::Arc;
    use weirdnet_audio_engine::{Scene, SceneEvent, SceneRenderer};
    let sound = Waveform::tone(48_000, 220.0, 2_000, 0.5).unwrap();
    let events: Vec<SceneEvent> = (0..300u64).map(|i| SceneEvent::new(i * 37, 0).with_gain(0.3).with_gate(500)).collect();
    let scene = Arc::new(Scene::new(48_000, 2, vec![sound], events, 64).unwrap());
    let mut renderer = SceneRenderer::new(scene);
    let mut buf = vec![0.0f32; 2 * 256];
    let before = ALLOCS.load(Ordering::SeqCst);
    for _ in 0..60 {
        renderer.render(&mut buf);
    }
    renderer.seek(100);
    for _ in 0..10 {
        renderer.render(&mut buf);
    }
    let after = ALLOCS.load(Ordering::SeqCst);
    assert_eq!(after, before, "the scene render path allocated {} times", after - before);
}
