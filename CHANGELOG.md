# Changelog

## [Unreleased]

## [0.5.0] - 2026-12-03

### Added

- `router`: a fan-in router of named endpoints (sources, inputs fed from other threads, chaining buses, taps and the device) with routes and gains, a deterministic sum order, refused bus loops, mute, per-destination solo, peak limiters and levels. The render path does not allocate.
- Feature `route`: the router is the local `Executor` of a weirdnet-audio-route graph (routes between its own endpoints; the rest is listed for a remote executor).

## [0.4.1] - 2026-12-03

### Changed

- `Command::SetGain` while playing ramps the master gain across one block instead of stepping, so a fader or a talkback ducker does not click. A gain set before the first block still applies at once.

## [0.4.0] - 2026-12-03

### Added

- `AudioSource`, `ManualSource` and `CpalSource` (feature `cpal`): the input boundary. A capture function gets interleaved f32 blocks from the device's input thread; `ManualSource` drives it from a test.
- `talkback`: `MicSwitch` (starts muted; push to talk; a mute from outside wins), `MicGate` (level gate with hold), `talkback_bus` (a separate mixer of mono speakers, each with a jitter buffer, volume and mute, a mute for all, and an "active" flag; allocation-free render) and `Ducker` (the smoothed music gain while someone talks; 0 dB is off).

## [0.3.0] - 2026-12-02

### Added

- `engine`, `Engine` and `EngineAudio`: the live engine. `Command`s (press with a tag, release, play, pause, locate, scene swap, master gain, panic) go to the audio thread through a bounded lock-free queue and apply at the next block; `Event`s (scene retired, voice started and ended, rejected) come back. A scene swap keeps the cursor, lets the old scene's voices finish on its own sounds and returns the old scene to be dropped off the audio thread.
- `Scene::with_loop`: a scene that repeats on an exact frame, with voices ringing across the wrap. A loop played live matches `render_offline` sample for sample at any block size.
- `SceneRenderer` gains live voices (`press`, `release`, `stop_all`, tags), `locate`, `replace_scene`, `render_voices` and `drain_ended`.
- The dry bus (the voices, before any gain) with an optional tap, the monitor bus the device plays, and `Timing`: output frames mapped to a monotonic clock for later transport sync.

## [0.2.0] - 2026-12-02

### Added

- `Scene`, `SceneEvent` and `SceneRenderer`: sounds plus sorted events in frames, mixed block by block from a fixed pool of 64 voices with sample-exact event starts, gated voices with a release fade, and an allocation-free render path.
- `render_offline` and `render_to_end`: the same mixer without a device, so an export matches live playback sample for sample whatever the block size.

## [0.1.0] - 2026-12-02

### Added

- `AudioSink`, `SinkConfig`, `RenderFn`, `SinkHandle`, `SinkStats` and `SinkError`: the output boundary, with an exact-config contract.
- `ManualSink`: a sink without a device, driven by the caller, for deterministic tests.
- `WaveformPlayer` and `PlayerControl`: play, pause, seek, loop and gain over a `Waveform`, with an allocation-free render path.
- `CpalSink` behind the `cpal` feature, and the `pipewire` feature for cpal's native PipeWire backend.
- `scripts/private-pipewire.sh`: runs the ignored device tests against a private PipeWire with a null sink.
