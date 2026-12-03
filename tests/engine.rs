//! The live engine against the offline mixer, on a manual sink.

use std::sync::Arc;
use weirdnet_audio_engine::{
    AudioSink, Command, Engine, EngineOptions, Event, ManualSink, NO_TAG, Scene, SceneEvent, SinkConfig, engine, render_offline,
};
use weirdnet_media::waveform::Waveform;

const RATE: u32 = 48_000;

fn ramp(frames: usize, start: f32) -> Waveform {
    Waveform::new(RATE, 1, (0..frames).map(|i| start + i as f32 * 0.001).collect::<Vec<f32>>()).unwrap()
}

fn loop_scene() -> Arc<Scene> {
    let events = vec![SceneEvent::new(0, 0), SceneEvent::new(300, 1), SceneEvent::new(700, 0).with_gain(0.5), SceneEvent::new(950, 1).with_gate(40)];
    Arc::new(Scene::new(RATE, 1, vec![ramp(400, 1.0), ramp(250, 10.0)], events, 16).unwrap().with_loop(1000).unwrap())
}

struct Rig {
    control: Engine,
    sink: ManualSink,
    _running: weirdnet_audio_engine::SinkHandle,
}

fn rig(options: EngineOptions) -> Rig {
    let config = SinkConfig::new(RATE, 1);
    let (control, audio) = engine(config, options).unwrap();
    let mut sink = ManualSink::new();
    let running = sink.start(config, audio.into_render()).unwrap();
    Rig { control, sink, _running: running }
}

impl Rig {
    fn render(&mut self, frames: usize) -> Vec<f32> {
        self.sink.render_block(frames).unwrap().to_vec()
    }

    fn events(&self) -> Vec<Event> {
        std::iter::from_fn(|| self.control.poll_event()).collect()
    }
}

#[test]
fn a_looping_scene_plays_the_same_samples_as_the_offline_mixer_at_any_block_size() {
    let scene = loop_scene();
    let expected = render_offline(&scene, 4500);
    for block in [1usize, 64, 97, 480, 1000, 1023, 1024, 1500, 3000] {
        let mut r = rig(EngineOptions::default());
        r.control.send(Command::SetScene(scene.clone())).unwrap();
        r.control.send(Command::Play).unwrap();
        let mut got = Vec::new();
        while got.len() < 4500 {
            let n = block.min(4500 - got.len());
            got.extend(r.render(n));
        }
        assert_eq!(got, expected.samples(), "block {block}");
    }
}

#[test]
fn a_press_sounds_in_the_next_block_and_reports_its_voice() {
    let mut r = rig(EngineOptions::default());
    let scene = Arc::new(Scene::new(RATE, 1, vec![ramp(100, 1.0)], vec![], 0).unwrap());
    r.control.send(Command::SetScene(scene)).unwrap();
    assert!(r.render(8).iter().all(|s| *s == 0.0));
    r.control.send(Command::Press { sound: 0, gain: 2.0, gated: false, tag: 5 }).unwrap();
    let b = r.render(4);
    assert_eq!(b, vec![2.0, 2.002, 2.004, 2.006]);
    assert!(r.events().iter().any(|e| matches!(e, Event::VoiceStarted { tag: 5 })));
    r.render(200);
    assert!(r.events().iter().any(|e| matches!(e, Event::VoiceEnded { tag: 5 })));
}

#[test]
fn a_gated_press_holds_until_release_and_a_one_shot_ignores_release() {
    let mut r = rig(EngineOptions::default());
    let scene = Arc::new(Scene::new(RATE, 1, vec![Waveform::new(RATE, 1, vec![1.0; 1000]).unwrap()], vec![], 10).unwrap());
    r.control.send(Command::SetScene(scene)).unwrap();
    r.control.send(Command::Press { sound: 0, gain: 1.0, gated: true, tag: 1 }).unwrap();
    r.control.send(Command::Press { sound: 0, gain: 0.25, gated: false, tag: 2 }).unwrap();
    assert!(r.render(100).iter().all(|s| (*s - 1.25).abs() < 1e-6), "both sound while held");
    r.control.send(Command::Release { tag: 1 }).unwrap();
    r.control.send(Command::Release { tag: 2 }).unwrap();
    let fade = r.render(20);
    assert!((fade[0] - 1.25).abs() < 1e-6 && fade[5] < 1.25 && fade[5] > 0.25);
    assert!(fade[10..].iter().all(|s| (*s - 0.25).abs() < 1e-6), "only the one-shot is left, still playing");
    let ended: Vec<u32> = r.events().iter().filter_map(|e| if let Event::VoiceEnded { tag } = e { Some(*tag) } else { None }).collect();
    assert_eq!(ended, vec![1]);
}

#[test]
fn pause_stops_the_scene_but_not_a_live_press_and_play_resumes_from_the_cursor() {
    let mut r = rig(EngineOptions::default());
    let scene = Arc::new(Scene::new(RATE, 1, vec![ramp(10, 1.0)], vec![SceneEvent::new(0, 0)], 0).unwrap().with_loop(1000).unwrap());
    r.control.send(Command::SetScene(scene)).unwrap();
    r.control.send(Command::Play).unwrap();
    r.render(120);
    assert_eq!(r.control.timing().transport_frame, 0, "the clock is read at the start of a block");
    r.control.send(Command::Pause).unwrap();
    r.render(10);
    let paused_at = r.control.timing();
    assert!(!paused_at.playing);
    assert_eq!(paused_at.transport_frame, 120);
    r.control.send(Command::Press { sound: 0, gain: 1.0, gated: false, tag: 9 }).unwrap();
    assert_eq!(r.render(2), vec![1.0, 1.001], "a press sounds while paused");
    r.control.send(Command::Play).unwrap();
    r.render(1);
    r.render(1);
    assert_eq!(r.control.timing().transport_frame, 121, "the scene carries on from where it stopped");
}

#[test]
fn the_loop_wraps_on_the_exact_frame_and_voices_ring_across_it() {
    let sounds = vec![Waveform::new(RATE, 1, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]).unwrap(), Waveform::new(RATE, 1, vec![100.0]).unwrap()];
    let scene = Arc::new(Scene::new(RATE, 1, sounds, vec![SceneEvent::new(0, 1), SceneEvent::new(8, 0)], 0).unwrap().with_loop(10).unwrap());
    let mut expected = vec![0.0f32; 20];
    expected[0] = 100.0;
    expected[8..14].copy_from_slice(&[1.0, 2.0, 3.0 + 100.0, 4.0, 5.0, 6.0]);
    expected[10] = 103.0;
    expected[18] = 1.0;
    expected[19] = 2.0;
    expected[10] = 103.0;
    expected[8..10].copy_from_slice(&[1.0, 2.0]);
    assert_eq!(render_offline(&scene, 20).samples(), &expected[..]);
    let mut r = rig(EngineOptions::default());
    r.control.send(Command::SetScene(scene)).unwrap();
    r.control.send(Command::Play).unwrap();
    let mut got = r.render(7);
    got.extend(r.render(13));
    assert_eq!(got, expected);
}

#[test]
fn locate_moves_the_cursor_and_wraps_into_the_loop() {
    let mut r = rig(EngineOptions::default());
    r.control.send(Command::SetScene(loop_scene())).unwrap();
    r.control.send(Command::Locate(2300)).unwrap();
    r.control.send(Command::Play).unwrap();
    r.render(1);
    assert_eq!(r.control.timing().transport_frame, 300);
    let w = render_offline(&loop_scene(), 2000);
    let live = {
        let mut r = rig(EngineOptions::default());
        r.control.send(Command::SetScene(loop_scene())).unwrap();
        r.control.send(Command::Locate(300)).unwrap();
        r.control.send(Command::Play).unwrap();
        r.render(400)
    };
    assert_eq!(live[0], 10.0, "the event at frame 300 starts on the first frame");
    assert_eq!(live[0], w.samples()[300] - 1.0 - 0.3, "the sound that was already ringing is not replayed after a locate");
}

#[test]
fn a_scene_swap_keeps_the_cursor_lets_old_voices_finish_and_hands_the_old_scene_back() {
    let mut r = rig(EngineOptions::default());
    let a = Arc::new(
        Scene::new(RATE, 1, vec![Waveform::new(RATE, 1, vec![1.0; 100]).unwrap()], vec![SceneEvent::new(10, 0)], 0).unwrap().with_loop(1000).unwrap(),
    );
    let b = Arc::new(
        Scene::new(RATE, 1, vec![Waveform::new(RATE, 1, vec![5.0; 100]).unwrap()], vec![SceneEvent::new(60, 0)], 0).unwrap().with_loop(1000).unwrap(),
    );
    r.control.send(Command::SetScene(a.clone())).unwrap();
    r.control.send(Command::Play).unwrap();
    r.render(50); // the voice of a plays from frame 10, with 60 frames to go
    r.control.send(Command::SetScene(b.clone())).unwrap();
    let w = r.render(100);
    // a's voice finishes on a's sounds (frames 50..110), b's event starts at its own frame 60.
    assert_eq!(w[0], 1.0);
    assert_eq!(w[9], 1.0);
    assert_eq!(w[10], 1.0 + 5.0, "b's event at frame 60 joins a's last frames");
    assert_eq!(w[59], 1.0 + 5.0);
    assert_eq!(w[60], 5.0, "a's voice is done");
    assert_eq!(r.control.timing().transport_frame, 50);
    r.render(10);
    // `a` came back and the engine holds no other reference.
    let back: Vec<Arc<Scene>> = r.events().into_iter().filter_map(|e| if let Event::SceneRetired(s) = e { Some(s) } else { None }).collect();
    assert_eq!(back.len(), 1);
    assert!(Arc::ptr_eq(&back[0], &a));
    drop(back);
    assert_eq!(Arc::strong_count(&a), 1);
}

#[test]
fn a_scene_for_another_format_is_refused() {
    let mut r = rig(EngineOptions::default());
    let wrong = Arc::new(Scene::new(44_100, 1, vec![], vec![], 0).unwrap());
    r.control.send(Command::SetScene(wrong)).unwrap();
    r.render(4);
    let evs = r.events();
    assert!(evs.iter().any(|e| matches!(e, Event::Rejected { tag } if *tag == NO_TAG)));
    assert!(evs.iter().any(|e| matches!(e, Event::SceneRetired(_))));
}

#[test]
fn a_press_of_an_unknown_sound_is_rejected_and_panic_stops_everything() {
    let mut r = rig(EngineOptions::default());
    let scene = Arc::new(Scene::new(RATE, 1, vec![Waveform::new(RATE, 1, vec![1.0; 1000]).unwrap()], vec![], 0).unwrap());
    r.control.send(Command::SetScene(scene)).unwrap();
    r.control.send(Command::Press { sound: 3, gain: 1.0, gated: false, tag: 4 }).unwrap();
    r.control.send(Command::Press { sound: 0, gain: 1.0, gated: false, tag: 6 }).unwrap();
    r.render(4);
    let evs = r.events();
    assert!(evs.iter().any(|e| matches!(e, Event::Rejected { tag: 4 })));
    r.control.send(Command::Panic).unwrap();
    assert!(r.render(16).iter().all(|s| *s == 0.0));
    assert!(r.events().iter().any(|e| matches!(e, Event::VoiceEnded { tag: 6 })));
}

#[test]
fn the_dry_tap_has_the_voices_before_the_master_gain() {
    let mut r = rig(EngineOptions { dry_tap_frames: 4096 });
    let scene = Arc::new(Scene::new(RATE, 1, vec![Waveform::new(RATE, 1, vec![0.5; 64]).unwrap()], vec![], 0).unwrap());
    r.control.send(Command::SetScene(scene)).unwrap();
    r.control.send(Command::SetGain(0.5)).unwrap();
    r.control.send(Command::Press { sound: 0, gain: 1.0, gated: false, tag: 1 }).unwrap();
    let out = r.render(100);
    let mut dry = vec![0.0f32; 100];
    assert_eq!(r.control.read_dry(&mut dry), 100);
    assert!(out[..64].iter().all(|s| *s == 0.25), "the monitor bus has the master gain");
    assert!(dry[..64].iter().all(|s| *s == 0.5), "the dry bus does not");
    assert!(dry[64..].iter().all(|s| *s == 0.0));
    assert_eq!(r.control.read_dry(&mut dry), 0);
}

#[test]
fn an_unread_dry_tap_drops_samples_and_counts_them_instead_of_blocking() {
    let mut r = rig(EngineOptions { dry_tap_frames: 128 });
    r.render(1000);
    assert_eq!(r.control.dropped_dry_samples(), 1000 - 128);
}

#[test]
fn the_clock_maps_frames_to_time_and_back() {
    let mut r = rig(EngineOptions::default());
    r.render(480);
    r.render(480);
    let t = r.control.timing();
    assert_eq!((t.output_frame, t.block_frames, t.callbacks), (480, 480, 2));
    assert!(t.callback_ns <= r.control.now_ns());
    assert_eq!(t.output_frame_at(t.callback_ns), 480);
    assert_eq!(t.output_frame_at(t.callback_ns + 10_000_000), 480 + 480);
    assert_eq!(t.ns_of_output_frame(480 + 48_000) as u64, t.callback_ns + 1_000_000_000);
    let round = t.ns_of_output_frame(5000);
    assert!((t.output_frame_at(round as u64) - 5000).abs() <= 1);
}

#[test]
fn a_mono_scene_plays_on_a_stereo_engine_only_if_the_scene_is_stereo() {
    assert!(engine(SinkConfig::new(RATE, 0), EngineOptions::default()).is_err());
    assert!(engine(SinkConfig::new(0, 2), EngineOptions::default()).is_err());
}

#[test]
fn many_swaps_in_a_row_all_come_back() {
    let mut r = rig(EngineOptions::default());
    let scenes: Vec<Arc<Scene>> = (0..40)
        .map(|i| {
            Arc::new(
                Scene::new(RATE, 1, vec![Waveform::new(RATE, 1, vec![i as f32; 500]).unwrap()], vec![SceneEvent::new(0, 0)], 0)
                    .unwrap()
                    .with_loop(100)
                    .unwrap(),
            )
        })
        .collect();
    r.control.send(Command::Play).unwrap();
    for s in &scenes {
        r.control.send(Command::SetScene(s.clone())).unwrap();
        r.render(30);
    }
    r.render(1500);
    let mut back = 0;
    while let Some(e) = r.control.poll_event() {
        if let Event::SceneRetired(_) = e {
            back += 1;
        }
    }
    // the last scene is still in use and its predecessor's tail may still be ringing.
    drop(scenes);
    assert!(back >= 38, "{back} came back");
}

#[test]
fn a_zero_loop_is_an_error() {
    let s = Scene::new(RATE, 1, vec![], vec![], 0).unwrap();
    assert!(s.with_loop(0).is_err());
}

#[test]
fn a_gain_change_while_playing_ramps_over_one_block() {
    let mut r = rig(EngineOptions::default());
    let scene = Arc::new(Scene::new(RATE, 1, vec![Waveform::new(RATE, 1, vec![0.5; 4096]).unwrap()], vec![], 0).unwrap());
    r.control.send(Command::SetScene(scene)).unwrap();
    r.control.send(Command::Press { sound: 0, gain: 1.0, gated: false, tag: 1 }).unwrap();
    assert!(r.render(64).iter().all(|s| *s == 0.5), "the first gain applies at once");
    r.control.send(Command::SetGain(0.25)).unwrap();
    let ramp = r.render(64);
    assert!(ramp.windows(2).all(|w| w[1] <= w[0]), "falls smoothly");
    assert!(ramp[0] > 0.48 && (ramp[63] - 0.125).abs() < 1e-6, "{} .. {}", ramp[0], ramp[63]);
    assert!(r.render(64).iter().all(|s| (*s - 0.125).abs() < 1e-6), "then holds");
}
