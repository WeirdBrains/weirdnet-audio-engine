# weirdnet-audio-engine agents

The collective `AGENTS.md` in `WeirdBrains/agent-rules` is mandatory and wins on conflict.
- The render function runs on the audio thread: it must not block, lock or allocate. `tests/no_alloc.rs` proves it for the player; keep that true for anything added.
- Everything above `AudioSink` is platform-free. Device code stays behind the trait and a feature, and never needs more than the sink's config.
- Tests never open a real audio device by default. Device tests are `#[ignore]` and refuse to run unless the audio server is the private PipeWire from `scripts/private-pipewire.sh`; never point them at a live session.
- No app-specific types or names.
- Build outside the source checkout, with `CARGO_TARGET_DIR` on a scratch disk; clean targets afterwards.
