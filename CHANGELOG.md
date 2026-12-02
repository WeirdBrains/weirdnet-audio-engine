# Changelog

## [Unreleased]

## [0.1.0] - 2026-12-02

### Added

- `AudioSink`, `SinkConfig`, `RenderFn`, `SinkHandle`, `SinkStats` and `SinkError`: the output boundary, with an exact-config contract.
- `ManualSink`: a sink without a device, driven by the caller, for deterministic tests.
- `WaveformPlayer` and `PlayerControl`: play, pause, seek, loop and gain over a `Waveform`, with an allocation-free render path.
- `CpalSink` behind the `cpal` feature, and the `pipewire` feature for cpal's native PipeWire backend.
- `scripts/private-pipewire.sh`: runs the ignored device tests against a private PipeWire with a null sink.
