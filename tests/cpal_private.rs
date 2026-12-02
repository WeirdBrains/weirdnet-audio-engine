//! Real-device checks, run only against a private PipeWire with a null sink (`scripts/private-pipewire.sh`). Ignored by default so
//! `cargo test` never opens an audio device on a developer's machine. Run:
//!
//! ```text
//! cargo test --features cpal --no-run
//! scripts/private-pipewire.sh cargo test --features cpal -- --ignored --nocapture
//! ```
#![cfg(feature = "cpal")]

use std::time::{Duration, Instant};
use weirdnet_audio_engine::{AudioSink, CpalSink, SinkError, WaveformPlayer};
use weirdnet_media::waveform::Waveform;

/// Refuses to run unless the audio server is the private one: a test must never make sound on the real speakers.
fn require_private_audio() {
    assert_eq!(std::env::var("WEIRDNET_PRIVATE_AUDIO").as_deref(), Ok("1"), "run through scripts/private-pipewire.sh");
    let run = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
    assert!(run.starts_with("/tmp/weirdnet-pw."), "XDG_RUNTIME_DIR {run} is not the private one");
    for var in ["PULSE_SERVER", "DBUS_SESSION_BUS_ADDRESS", "PIPEWIRE_RUNTIME_DIR", "DISPLAY", "WAYLAND_DISPLAY"] {
        assert!(std::env::var_os(var).is_none(), "{var} must not be set");
    }
}

fn play_one_second(mut sink: CpalSink) {
    let cfg = sink.default_config().expect("a default config");
    println!("default config: {cfg:?}");
    let frames = cfg.sample_rate as usize; // one second
    let tone = Waveform::tone(cfg.sample_rate, 440.0, frames, 0.2).unwrap();
    let tone = if cfg.channels == 1 { tone } else { tone.to_stereo().unwrap() };
    let (player, control) = WaveformPlayer::new(tone, &cfg).expect("the player takes the device's own config");
    let handle = sink.start(cfg, player.into_render()).expect("the stream starts");
    println!("running: {} at {:?}", handle.description(), handle.config());
    assert_eq!(handle.config().sample_rate, cfg.sample_rate);
    assert_eq!(sink.start(cfg, Box::new(|_| {})).unwrap_err(), SinkError::AlreadyStarted, "a second stream is refused while one runs");

    let started = Instant::now();
    control.play();
    while !control.is_finished() && started.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let took = started.elapsed();
    println!(
        "finished={} after {took:?}; callbacks={} xruns={} errors={}",
        control.is_finished(),
        handle.stats().callbacks(),
        handle.stats().xruns(),
        handle.stats().errors()
    );
    assert!(control.is_finished(), "playback did not finish in 8 s");
    assert_eq!(control.position(), frames as u64);
    assert!(took >= Duration::from_millis(900), "the device is paced in real time: one second took {took:?}");
    assert!(took < Duration::from_millis(2500), "and not far slower: {took:?}");
    assert!(handle.stats().callbacks() > 5);
    assert_eq!(handle.stats().errors(), 0);
    drop(handle);
    // After the handle is dropped the sink can start again.
    let again = sink.start(cfg, Box::new(|out: &mut [f32]| out.fill(0.0))).expect("restart after stop");
    drop(again);
}

#[test]
#[ignore = "opens an audio device: run through scripts/private-pipewire.sh"]
fn plays_a_waveform_through_alsa_to_the_private_null_sink() {
    require_private_audio();
    play_one_second(CpalSink::new());
}

#[test]
#[ignore = "opens an audio device: run through scripts/private-pipewire.sh"]
fn an_impossible_request_is_an_error_with_the_device_default_attached() {
    require_private_audio();
    let mut sink = CpalSink::new();
    // Servers are generous (PipeWire's ALSA plugin takes 64 channels), so ask for something no device has.
    let want = weirdnet_audio_engine::SinkConfig::new(48_000, 60_000);
    match sink.start(want, Box::new(|_| {})) {
        Err(SinkError::UnsupportedConfig { requested, supported }) => {
            assert_eq!(requested, want);
            println!("device offers {supported:?}");
            assert!(supported.is_some(), "the error carries the device's own config to retry with");
        }
        other => panic!("expected UnsupportedConfig, got {other:?}"),
    }
    assert!(sink.start(weirdnet_audio_engine::SinkConfig::new(48_000, 2), Box::new(|_| {})).is_ok(), "a failed start leaves the sink usable");
}

#[cfg(feature = "pipewire")]
#[test]
#[ignore = "opens an audio device: run through scripts/private-pipewire.sh"]
fn plays_through_the_native_pipewire_host() {
    require_private_audio();
    play_one_second(CpalSink::pipewire().expect("the private PipeWire is reachable"));
}
