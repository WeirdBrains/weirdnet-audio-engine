# Changelog

## [Unreleased]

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
