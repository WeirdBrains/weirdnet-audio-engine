use crate::{RenderFn, SinkConfig};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use weirdnet_media::waveform::Waveform;

const NO_SEEK: u64 = u64::MAX;

/// Why a waveform cannot be played on a sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerError {
    /// The waveform and the sink run at different sample rates. Resampling is not part of the player.
    RateMismatch { waveform: u32, sink: u32 },
    /// There is no mapping from the waveform's channel count to the sink's.
    UnsupportedChannels { waveform: u16, sink: u16 },
}

impl std::fmt::Display for PlayerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlayerError::RateMismatch { waveform, sink } => write!(f, "the waveform is {waveform} Hz but the sink runs at {sink} Hz"),
            PlayerError::UnsupportedChannels { waveform, sink } => {
                write!(f, "cannot play {waveform} channels on {sink} output channels")
            }
        }
    }
}

impl std::error::Error for PlayerError {}

struct Shared {
    playing: AtomicBool,
    looping: AtomicBool,
    finished: AtomicBool,
    gain_bits: AtomicU32,
    position: AtomicU64,
    seek: AtomicU64,
    frames: u64,
}

/// The control-thread side of a [`WaveformPlayer`]: cheap to clone, lock-free, every call takes effect at the start of the next block.
#[derive(Clone)]
pub struct PlayerControl {
    shared: Arc<Shared>,
}

impl PlayerControl {
    /// Starts or resumes. After the end was reached it starts again from the beginning.
    pub fn play(&self) {
        if self.shared.finished.swap(false, Ordering::AcqRel) {
            self.shared.seek.store(0, Ordering::Release);
        }
        self.shared.playing.store(true, Ordering::Release);
    }

    /// Stops at the current position.
    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Release);
    }

    /// Moves to `frame` (clamped to the end). Works while paused.
    pub fn seek(&self, frame: u64) {
        self.shared.finished.store(false, Ordering::Release);
        self.shared.seek.store(frame.min(self.shared.frames), Ordering::Release);
    }

    /// Wrap to the start at the end instead of finishing.
    pub fn set_looping(&self, looping: bool) {
        self.shared.looping.store(looping, Ordering::Release);
    }

    /// Linear gain applied to the output. Non-finite values are ignored; negative inverts.
    pub fn set_gain(&self, gain: f32) {
        if gain.is_finite() {
            self.shared.gain_bits.store(gain.to_bits(), Ordering::Release);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Acquire)
    }

    /// True once playback reached the end without looping. Cleared by `play` and `seek`.
    pub fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }

    /// The frame the player will play next, as of the end of the last block.
    pub fn position(&self) -> u64 {
        self.shared.position.load(Ordering::Acquire)
    }
}

/// Plays one [`Waveform`] into a sink's buffers: mono and stereo to any sink with a channel mapping, no resampling. Create it with the
/// sink's config, keep the [`PlayerControl`], and hand [`WaveformPlayer::into_render`] to [`AudioSink::start`](crate::AudioSink::start).
/// It starts paused.
pub struct WaveformPlayer {
    waveform: Waveform,
    out_channels: usize,
    position: u64,
    shared: Arc<Shared>,
}

impl WaveformPlayer {
    pub fn new(waveform: Waveform, config: &SinkConfig) -> Result<(WaveformPlayer, PlayerControl), PlayerError> {
        if waveform.sample_rate() != config.sample_rate {
            return Err(PlayerError::RateMismatch { waveform: waveform.sample_rate(), sink: config.sample_rate });
        }
        let (s, o) = (waveform.channels(), config.channels);
        let mappable = s == o || s == 1 || (s == 2 && o >= 1);
        if !mappable {
            return Err(PlayerError::UnsupportedChannels { waveform: s, sink: o });
        }
        let shared = Arc::new(Shared {
            playing: AtomicBool::new(false),
            looping: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            gain_bits: AtomicU32::new(1.0f32.to_bits()),
            position: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            frames: waveform.frames() as u64,
        });
        let control = PlayerControl { shared: shared.clone() };
        Ok((WaveformPlayer { waveform, out_channels: usize::from(o), position: 0, shared }, control))
    }

    /// Fills `out` (interleaved, a whole number of output frames; any trailing partial frame is silenced). Allocation-free and lock-free.
    pub fn render(&mut self, out: &mut [f32]) {
        let oc = self.out_channels;
        let sh = &*self.shared;
        let seek = sh.seek.swap(NO_SEEK, Ordering::AcqRel);
        if seek != NO_SEEK {
            self.position = seek.min(sh.frames);
        }
        if !sh.playing.load(Ordering::Acquire) {
            out.fill(0.0);
            return;
        }
        let looping = sh.looping.load(Ordering::Acquire);
        let gain = f32::from_bits(sh.gain_bits.load(Ordering::Acquire));
        let src_ch = usize::from(self.waveform.channels());
        let samples = self.waveform.samples();
        let mut chunks = out.chunks_exact_mut(oc);
        for frame in &mut chunks {
            if self.position >= sh.frames {
                if looping && sh.frames > 0 {
                    self.position = 0;
                } else {
                    frame.fill(0.0);
                    sh.finished.store(true, Ordering::Release);
                    sh.playing.store(false, Ordering::Release);
                    continue;
                }
            }
            let at = self.position as usize * src_ch;
            let src = &samples[at..at + src_ch];
            match (src_ch, oc) {
                (s, o) if s == o => {
                    for (d, x) in frame.iter_mut().zip(src) {
                        *d = x * gain;
                    }
                }
                (1, _) => {
                    frame.fill(0.0);
                    frame[0] = src[0] * gain;
                    if oc > 1 {
                        frame[1] = src[0] * gain;
                    }
                }
                (2, 1) => frame[0] = (src[0] + src[1]) * 0.5 * gain,
                _ => {
                    // Stereo to more than two channels: left and right in the first two, silence in the rest.
                    frame.fill(0.0);
                    frame[0] = src[0] * gain;
                    frame[1] = src[1] * gain;
                }
            }
            self.position += 1;
        }
        chunks.into_remainder().fill(0.0);
        sh.position.store(self.position, Ordering::Release);
    }

    /// The render function for [`AudioSink::start`](crate::AudioSink::start).
    pub fn into_render(mut self) -> RenderFn {
        Box::new(move |out: &mut [f32]| self.render(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioSink, ManualSink};

    fn ramp(rate: u32, channels: u16, frames: usize) -> Waveform {
        let n = frames * usize::from(channels);
        Waveform::new(rate, channels, (0..n).map(|i| (i + 1) as f32 / 1000.0).collect::<Vec<f32>>()).unwrap()
    }

    struct Rig {
        sink: ManualSink,
        control: PlayerControl,
        _handle: crate::SinkHandle,
    }

    fn rig(w: Waveform, out_channels: u16) -> Rig {
        let cfg = SinkConfig::new(w.sample_rate(), out_channels);
        let (player, control) = WaveformPlayer::new(w, &cfg).unwrap();
        let mut sink = ManualSink::new();
        let handle = sink.start(cfg, player.into_render()).unwrap();
        Rig { sink, control, _handle: handle }
    }

    #[test]
    fn starts_paused_and_silent_then_plays_exactly_the_samples_whatever_the_block_size() {
        let w = ramp(48_000, 2, 100);
        for block in [1usize, 3, 7, 64, 100, 1000] {
            let r = rig(w.clone(), 2);
            assert_eq!(r.sink.render_block(4).unwrap(), vec![0.0; 8], "paused is silent");
            r.control.play();
            let got = r.sink.render_blocks(100, block).unwrap();
            assert_eq!(got, w.samples(), "block {block}");
        }
    }

    #[test]
    fn after_the_end_it_is_silent_and_finished_and_play_restarts() {
        let w = ramp(48_000, 1, 10);
        let r = rig(w.clone(), 1);
        r.control.play();
        let got = r.sink.render_block(15).unwrap();
        assert_eq!(&got[..10], w.samples());
        assert_eq!(&got[10..], &[0.0; 5]);
        assert!(r.control.is_finished() && !r.control.is_playing());
        assert_eq!(r.control.position(), 10);
        assert_eq!(r.sink.render_block(3).unwrap(), vec![0.0; 3]);
        r.control.play();
        assert!(!r.control.is_finished());
        assert_eq!(r.sink.render_block(10).unwrap(), w.samples(), "plays again from the start");
    }

    #[test]
    fn pause_keeps_the_position_and_seek_moves_it() {
        let w = ramp(48_000, 1, 20);
        let r = rig(w.clone(), 1);
        r.control.play();
        assert_eq!(r.sink.render_block(5).unwrap(), &w.samples()[..5]);
        r.control.pause();
        assert_eq!(r.sink.render_block(5).unwrap(), vec![0.0; 5]);
        assert_eq!(r.control.position(), 5);
        r.control.play();
        assert_eq!(r.sink.render_block(2).unwrap(), &w.samples()[5..7]);
        r.control.seek(15);
        assert_eq!(r.sink.render_block(5).unwrap(), &w.samples()[15..20]);
        r.control.seek(1_000_000);
        r.control.play();
        assert_eq!(r.sink.render_block(2).unwrap(), vec![0.0, 0.0], "past the end clamps to the end");
        assert!(r.control.is_finished());
        r.control.seek(0);
        assert!(!r.control.is_finished());
    }

    #[test]
    fn seeking_while_paused_applies_on_the_next_block_and_playing_continues_from_there() {
        let w = ramp(48_000, 1, 20);
        let r = rig(w.clone(), 1);
        r.control.seek(10);
        assert_eq!(r.sink.render_block(1).unwrap(), vec![0.0], "still paused");
        assert_eq!(r.control.position(), 0, "the position updates when playing; the seek is held until then");
        r.control.play();
        assert_eq!(r.sink.render_block(2).unwrap(), vec![w.samples()[10], w.samples()[11]]);
    }

    #[test]
    fn looping_wraps_seamlessly_across_blocks() {
        let w = ramp(48_000, 1, 6);
        let r = rig(w.clone(), 1);
        r.control.set_looping(true);
        r.control.play();
        let got = r.sink.render_blocks(20, 4).unwrap();
        let expect: Vec<f32> = (0..20).map(|i| w.samples()[i % 6]).collect();
        assert_eq!(got, expect);
        assert!(!r.control.is_finished() && r.control.is_playing());
    }

    #[test]
    fn gain_scales_and_ignores_non_finite() {
        let w = ramp(48_000, 1, 4);
        let r = rig(w.clone(), 1);
        r.control.play();
        r.control.set_gain(0.5);
        r.control.set_gain(f32::NAN);
        let got = r.sink.render_block(2).unwrap();
        assert_eq!(got, vec![w.samples()[0] * 0.5, w.samples()[1] * 0.5]);
        r.control.set_gain(-1.0);
        assert_eq!(r.sink.render_block(1).unwrap(), vec![-w.samples()[2]]);
    }

    #[test]
    fn channel_mapping() {
        // Mono to stereo duplicates; to 4 channels fills the first two.
        let mono = Waveform::new(48_000, 1, vec![0.25, 0.5]).unwrap();
        let r = rig(mono.clone(), 2);
        r.control.play();
        assert_eq!(r.sink.render_block(2).unwrap(), vec![0.25, 0.25, 0.5, 0.5]);
        let r = rig(mono, 4);
        r.control.play();
        assert_eq!(r.sink.render_block(1).unwrap(), vec![0.25, 0.25, 0.0, 0.0]);
        // Stereo to mono averages; to 4 channels keeps left and right.
        let st = Waveform::new(48_000, 2, vec![0.2, 0.6, -0.5, 0.5]).unwrap();
        let r = rig(st.clone(), 1);
        r.control.play();
        let got = r.sink.render_block(2).unwrap();
        assert!((got[0] - 0.4).abs() < 1e-6 && got[1].abs() < 1e-6);
        let r = rig(st, 4);
        r.control.play();
        assert_eq!(r.sink.render_block(1).unwrap(), vec![0.2, 0.6, 0.0, 0.0]);
    }

    #[test]
    fn mismatches_are_errors_not_garbage() {
        let w = ramp(44_100, 2, 4);
        assert_eq!(
            WaveformPlayer::new(w.clone(), &SinkConfig::new(48_000, 2)).err(),
            Some(PlayerError::RateMismatch { waveform: 44_100, sink: 48_000 })
        );
        let six = Waveform::new(48_000, 6, vec![0.0; 12]).unwrap();
        assert_eq!(WaveformPlayer::new(six, &SinkConfig::new(48_000, 2)).err(), Some(PlayerError::UnsupportedChannels { waveform: 6, sink: 2 }));
        assert!(PlayerError::RateMismatch { waveform: 1, sink: 2 }.to_string().contains("1 Hz"));
    }

    #[test]
    fn an_empty_waveform_finishes_at_once_even_when_looping() {
        let r = rig(Waveform::silence(48_000, 2, 0).unwrap(), 2);
        r.control.set_looping(true);
        r.control.play();
        assert_eq!(r.sink.render_block(3).unwrap(), vec![0.0; 6]);
        assert!(r.control.is_finished());
    }

    #[test]
    fn a_partial_trailing_frame_is_silenced() {
        let w = ramp(48_000, 2, 4);
        let (mut p, c) = WaveformPlayer::new(w, &SinkConfig::new(48_000, 2)).unwrap();
        c.play();
        let mut buf = [f32::NAN; 5];
        p.render(&mut buf);
        assert!(buf[..4].iter().all(|s| s.is_finite()));
        assert_eq!(buf[4], 0.0);
    }
}
