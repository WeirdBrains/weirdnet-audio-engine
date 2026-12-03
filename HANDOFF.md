# Handoff

Running log for [weirdnet-audio-engine](https://github.com/WeirdBrains/weirdnet-audio-engine), newest first. Shared rules: the collective `AGENTS.md` and this repo's [AGENTS.md](AGENTS.md).

## 2026-12-03: 0.5.0 released (the router, SongNotes S1)

- Released `weirdnet-audio-engine` 0.5.0 (tag v0.5.0) after green CI on 1093530 (Linux, macOS, Windows). On [crates.io](https://crates.io/crates/weirdnet-audio-engine/0.5.0); docs at [docs.rs](https://docs.rs/weirdnet-audio-engine/0.5.0/weirdnet_audio_engine/).

- What changed: `src/router.rs` (`router`, `RouterControl`, `RouterAudio`, `RouterInput`, `RouterTap`, `Route`, `RouterError`, `MAX_ENDPOINTS` 64, `DEVICE`) and, behind the new feature `route`, `src/route_exec.rs` implementing `weirdnet_audio_route::Executor`. The graph owns routes between its own ports; the router keeps its own wiring (a bus to the device). CI now builds and tests with `cpal,route`.
- Checks: `tests/router.rs` (fan-in and fan-out, the same bytes for the same routes in any order, chained buses, loops and wrong directions refused with nothing changed, mute and per-destination solo, the limiter ceiling and recovery, an input fed from another thread, 64 endpoints and blocks longer than a chunk), `tests/route_exec.rs` (a graph with a remote edge, a disabled edge and a sink, the same bytes after `to_records`/`from_records`, a refused graph, a dropped connection), and `tests/no_alloc.rs` for the router render.
- Next: S2, remote edges in weirdnet-audio-stream.

## 2026-12-03: 0.4.1 released (gain ramp)

- Released `weirdnet-audio-engine` 0.4.1 (tag v0.4.1) after green CI on aae41b4. On [crates.io](https://crates.io/crates/weirdnet-audio-engine/0.4.1).
- What changed: a master gain change while playing ramps across one block (no zipper clicks when the drum machine ducks under talkback); a gain set before the first block applies at once. New test `a_gain_change_while_playing_ramps_over_one_block`; the sample-exact and allocation tests still pass.

## 2026-12-03: 0.4.0 released (input and talkback)

- Released `weirdnet-audio-engine` 0.4.0 (tag v0.4.0) after green CI on e8cd7e8 (Linux, macOS, Windows). On [crates.io](https://crates.io/crates/weirdnet-audio-engine/0.4.0); docs at [docs.rs](https://docs.rs/weirdnet-audio-engine/0.4.0/weirdnet_audio_engine/).
- What changed: `src/input.rs` (`AudioSource`, `CaptureFn`, `ManualSource`, `CpalSource` behind `cpal`) and `src/talkback.rs` (`MicSwitch` starting muted with push to talk and a forced mute, `MicGate`, `talkback_bus` with per-speaker lock-free queues, a jitter prebuffer, volume, mute, mute-all and an active flag, and `Ducker`). Talkback is its own bus; nothing here mixes it into music.
- Checks run: fmt, clippy `-D warnings` (all features and none), docs with `-D warnings`, 35 unit tests plus the integration and doc tests.
- Next: SongNotes C6 uses this in the collab app (talkback) and the drum machine (ducking).


## 2026-12-02: 0.3.0 released

- Released `weirdnet-audio-engine` 0.3.0 (commit b70d55a, tag v0.3.0): the live engine. On [crates.io](https://crates.io/crates/weirdnet-audio-engine/0.3.0); docs.rs built it ([docs](https://docs.rs/weirdnet-audio-engine/0.3.0/weirdnet_audio_engine/)). CI was green on the release commit (Linux, macOS, Windows).
- 0.2.0 was released while its CI was red: the first live-engine commit failed one test (a global allocation counter that other test threads polluted) and my release wait loop ignored the result. The crate itself was fine (only a test was wrong). The test counts allocations per thread now (3d94a6f) and the release is gated on green CI.
- The live engine has now also run on a real cpal stream: `drummachine-desktop` plays through it on cpal's PipeWire host (private null sink) at buffers of 128, 256 and 1024 frames, with hot keys, loop and gate pads, and no errors in the log.

## 2026-12-02: the live engine

What changed: `src/engine.rs` adds `engine`, `Engine`, `EngineAudio`, `Command`, `Event`, `EngineOptions` and `Timing`; `Scene::with_loop`; and in `SceneRenderer` live voices (`press`, `release`, `stop_all`, tags), `locate`, `replace_scene`, `render_voices` and `drain_ended`. Voices now count their own frames, so a gate or a release survives a loop wrap. Commands travel in a bounded `crossbeam-queue` `ArrayQueue` (512 deep) and events come back the same way; a scene swap waits a block if the previous retired scene has not left yet. The clock is written once per callback behind a sequence number so a reader never sees half an update.

Checks run: `cargo fmt --check`, `cargo clippy --all-targets --all-features -D warnings` and `cargo test`: 14 engine tests (a looping scene live against `render_offline` at nine block sizes, wrap and ring across the loop, press, gate and one-shot, pause with a live press, locate, scene swap with the old scene handed back, a refused format, rejected presses and panic, the dry tap before and after the master gain, a full tap that drops and counts, the clock maths, forty swaps in a row), and a counting-allocator test for the whole live path with presses, releases, swaps, pause, locate, panic and the tap.

Not tested: a device test of the live engine (the cpal path ran only for the player), the cost of a busy scene in a real callback, and the dry tap's use from another thread under load.

What's left and next: release 0.3.0 once CI is green on all three platforms.

## 2026-12-02: 0.2.0 released

What changed: [0.2.0](https://crates.io/crates/weirdnet-audio-engine/0.2.0) is on crates.io (tag `v0.2.0`, docs on [docs.rs](https://docs.rs/weirdnet-audio-engine/0.2.0)). The release commit went out while the CI run of the scene commit was red on Windows: the allocation tests shared one global counter that the test harness also bumped. The crate itself was not affected, only the test. The next commit, `f2ca0fa`, counts allocations per thread and CI is green again on Linux, macOS and Windows.

What's left and next: the live engine (transport, command and event queues, scene swap, monitor bus) as 0.3.0.

## 2026-12-02: scenes and the offline renderer

What changed: `Scene`, `SceneEvent`, `SceneRenderer`, `render_offline` and `render_to_end` in `src/scene.rs`. One mixer for a device and for an export: a fixed pool of 64 voices, blocks split at event boundaries so events start on their exact frame, gated voices fade out over the scene's release, mono sounds play on every channel, the oldest voice is stolen when the pool is full. Nothing allocates in `render` (a counting-allocator test that counts per thread).

Checks run: `cargo fmt --check`, `cargo clippy --all-targets --all-features -D warnings`, `cargo test` (12 new unit tests: exact event frames, summing, gain, mono and stereo, gate fade and cut, tails and `end_frame`, voice stealing, seek, validation errors, sort order, and the block size never changing a sample at sizes 1 to 149; one new no-allocation test).

Not tested: no device test for the scene renderer yet; a long scene's cost in a real callback is not measured.

What's left and next: release 0.2.0 once CI is green.

## 2026-12-02: released 0.1.0

What changed: the first release with `scripts/weirdnet-release/run cut --first`. Release commit [`2394e8e`](https://github.com/WeirdBrains/weirdnet-audio-engine/commit/2394e8edb1a3256dbb074045b53016405b9158fa), tag [`v0.1.0`](https://github.com/WeirdBrains/weirdnet-audio-engine/releases/tag/v0.1.0), on [crates.io](https://crates.io/crates/weirdnet-audio-engine/0.1.0) and [docs.rs](https://docs.rs/weirdnet-audio-engine/0.1.0).

Checks run: CI on the commit before the release (green on Linux, macOS and Windows), the release tool's checks (fmt, clippy `-D warnings`, tests, docs), `cargo publish` verification.

Not tested: as in the seed entry.

What's left and next: nothing for this release.

## 2026-12-02: seeded 0.1.0

What changed: the first version of the crate. `AudioSink` (`default_config`, `start` with an exact config or `UnsupportedConfig`), `SinkConfig`, `RenderFn`, `SinkHandle`, `SinkStats`, `SinkError`; `ManualSink` for deterministic tests; `WaveformPlayer` with `PlayerControl` (play, pause, seek, loop, gain, position) over [weirdnet-media](https://github.com/WeirdBrains/weirdnet-media)'s `waveform::Waveform`; `CpalSink` behind the feature `cpal` (and `pipewire` for cpal's native backend). `scripts/private-pipewire.sh` runs the ignored device tests against a private PipeWire with a null sink. CI on Linux (with `libasound2-dev`), macOS and Windows, with the vendored `weirdnet-release` (helpers 0.5.1).

Checks run: `cargo fmt --check`, `cargo clippy --all-targets -D warnings` with no features, with `cpal` and with all features, `cargo test` (16 unit tests, the no-allocation test, a doc example; 18 unit tests with `cpal`), `cargo doc --no-deps --features cpal` with `-D warnings`, and the two ignored device tests through `scripts/private-pipewire.sh` (the player plays a second of tone through ALSA into the null sink; an impossible config is an error carrying the device default).

Not tested: CI does not run the device tests or build the `pipewire` feature (it needs PipeWire development packages); other cpal backends (CoreAudio, WASAPI, AAudio) are built but not exercised; no listening tests.

What's left and next: release 0.1.0 with `scripts/weirdnet-release/run --first` once CI is green.
