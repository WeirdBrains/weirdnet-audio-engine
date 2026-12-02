use crate::sink::validate;
use crate::{AudioSink, RenderFn, SinkConfig, SinkError, SinkHandle, SinkStats};
use std::sync::{Arc, Mutex};

struct Running {
    config: SinkConfig,
    render: RenderFn,
}

/// A sink with no device. [`ManualSink::render_block`] plays the part of the device's callback, so a test decides exactly when and how much
/// audio is pulled. It accepts any valid config.
#[derive(Clone)]
pub struct ManualSink {
    running: Arc<Mutex<Option<Running>>>,
    stats: SinkStats,
    default: SinkConfig,
}

impl Default for ManualSink {
    fn default() -> Self {
        ManualSink::new()
    }
}

struct Stop(Arc<Mutex<Option<Running>>>);

impl Drop for Stop {
    fn drop(&mut self) {
        if let Ok(mut r) = self.0.lock() {
            *r = None;
        }
    }
}

impl ManualSink {
    /// A manual sink that reports 48 kHz stereo as its default.
    pub fn new() -> Self {
        ManualSink { running: Arc::default(), stats: SinkStats::new(), default: SinkConfig::new(48_000, 2) }
    }

    pub fn is_running(&self) -> bool {
        self.running.lock().is_ok_and(|r| r.is_some())
    }

    pub fn stats(&self) -> &SinkStats {
        &self.stats
    }

    /// Calls the render function once for `frames` frames and returns the interleaved samples (`None` if the sink is not running).
    /// The buffer is filled with a sentinel first, so a render function that forgets to write shows up in a test.
    pub fn render_block(&self, frames: usize) -> Option<Vec<f32>> {
        let mut guard = self.running.lock().ok()?;
        let running = guard.as_mut()?;
        let mut buffer = vec![f32::NAN; frames * usize::from(running.config.channels)];
        (running.render)(&mut buffer);
        self.stats.record_callback();
        Some(buffer)
    }

    /// Pulls `frames` frames in blocks of `block` frames (the last one shorter) and returns them joined, like a device would.
    pub fn render_blocks(&self, frames: usize, block: usize) -> Option<Vec<f32>> {
        let block = block.max(1);
        let mut out = Vec::new();
        let mut left = frames;
        while left > 0 {
            let n = left.min(block);
            out.extend(self.render_block(n)?);
            left -= n;
        }
        Some(out)
    }
}

impl AudioSink for ManualSink {
    fn default_config(&self) -> Result<SinkConfig, SinkError> {
        Ok(self.default)
    }

    fn start(&mut self, config: SinkConfig, render: RenderFn) -> Result<SinkHandle, SinkError> {
        validate(config)?;
        let mut running = self.running.lock().map_err(|_| SinkError::Backend("poisoned".into()))?;
        if running.is_some() {
            return Err(SinkError::AlreadyStarted);
        }
        *running = Some(Running { config, render });
        Ok(SinkHandle::new(config, "manual sink (no device)", self.stats.clone(), Box::new(Stop(self.running.clone()))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silence_fill(v: f32) -> RenderFn {
        Box::new(move |out: &mut [f32]| out.fill(v))
    }

    #[test]
    fn renders_what_the_function_writes_and_counts_calls() {
        let mut sink = ManualSink::new();
        assert!(sink.render_block(4).is_none(), "not running yet");
        let handle = sink.start(SinkConfig::new(44_100, 2), silence_fill(0.5)).unwrap();
        assert_eq!(handle.config(), SinkConfig::new(44_100, 2));
        let block = sink.render_block(3).unwrap();
        assert_eq!(block, vec![0.5; 6]);
        assert_eq!(sink.stats().callbacks(), 1);
        assert_eq!(sink.render_blocks(10, 4).unwrap().len(), 20);
        assert_eq!(sink.stats().callbacks(), 4, "10 frames in blocks of 4 is 3 more calls");
    }

    #[test]
    fn the_buffer_is_pre_filled_with_a_sentinel_so_a_silent_bug_is_visible() {
        let mut sink = ManualSink::new();
        let _h = sink.start(SinkConfig::new(48_000, 1), Box::new(|_out: &mut [f32]| {})).unwrap();
        assert!(sink.render_block(2).unwrap().iter().all(|s| s.is_nan()));
    }

    #[test]
    fn dropping_the_handle_stops_it_and_allows_a_restart() {
        let mut sink = ManualSink::new();
        let h = sink.start(SinkConfig::new(48_000, 2), silence_fill(0.1)).unwrap();
        assert!(sink.is_running());
        assert_eq!(sink.start(SinkConfig::new(48_000, 2), silence_fill(0.2)).unwrap_err(), SinkError::AlreadyStarted);
        drop(h);
        assert!(!sink.is_running());
        assert!(sink.render_block(1).is_none());
        let _h2 = sink.start(SinkConfig::new(48_000, 2), silence_fill(0.2)).unwrap();
        assert_eq!(sink.render_block(1).unwrap(), vec![0.2, 0.2]);
    }

    #[test]
    fn invalid_configs_are_rejected_and_do_not_start() {
        let mut sink = ManualSink::new();
        for c in [SinkConfig::new(0, 2), SinkConfig::new(48_000, 0), SinkConfig::new(48_000, 2).with_buffer_frames(0)] {
            assert!(matches!(sink.start(c, silence_fill(0.0)), Err(SinkError::InvalidConfig(_))), "{c:?}");
        }
        assert!(!sink.is_running());
    }

    #[test]
    fn zero_frames_is_fine_and_the_default_is_reported() {
        let mut sink = ManualSink::new();
        assert_eq!(sink.default_config().unwrap(), SinkConfig::new(48_000, 2));
        let _h = sink.start(SinkConfig::new(48_000, 2), silence_fill(0.0)).unwrap();
        assert_eq!(sink.render_block(0).unwrap(), Vec::<f32>::new());
        assert_eq!(sink.render_blocks(0, 4).unwrap(), Vec::<f32>::new());
    }

    #[test]
    fn errors_have_readable_messages() {
        let e = SinkError::UnsupportedConfig { requested: SinkConfig::new(96_000, 6), supported: Some(SinkConfig::new(48_000, 2)) };
        let text = e.to_string();
        assert!(text.contains("96000") && text.contains("48000"), "{text}");
        assert_eq!(SinkError::NoDevice.to_string(), "no audio output device");
    }
}
