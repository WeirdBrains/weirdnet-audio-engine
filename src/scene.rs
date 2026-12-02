//! A [`Scene`] (sounds plus a sorted list of events in frames) and the [`SceneRenderer`] that mixes it.
//!
//! The renderer is the one mixer: a device callback calls [`SceneRenderer::render`] block by block, and [`render_offline`] calls the same
//! function without a device, so an export matches live playback sample for sample whatever the block size. Each block is split at event
//! boundaries, so an event starts on its exact frame. Voices live in a fixed pool; nothing in [`SceneRenderer::render`] allocates.

use std::sync::Arc;
use weirdnet_media::waveform::Waveform;

/// The size of the voice pool. When it is full, the oldest voice is stolen.
pub const MAX_VOICES: usize = 64;

/// One sound starting at a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneEvent {
    /// The frame it starts on, counted from the start of the scene.
    pub at: u64,
    /// An index into [`Scene::sounds`].
    pub sound: u32,
    /// Linear gain.
    pub gain: f32,
    /// A gate: after this many frames the voice fades out over the scene's release. `None` plays the sound to its end.
    pub gate_frames: Option<u64>,
}

impl SceneEvent {
    /// A one-shot at `at` with unity gain.
    pub fn new(at: u64, sound: u32) -> Self {
        SceneEvent { at, sound, gain: 1.0, gate_frames: None }
    }

    pub fn with_gain(mut self, gain: f32) -> Self {
        self.gain = gain;
        self
    }

    pub fn with_gate(mut self, frames: u64) -> Self {
        self.gate_frames = Some(frames);
        self
    }
}

/// Why a scene could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneError {
    ZeroSampleRate,
    ZeroChannels,
    /// A sound runs at another sample rate than the scene.
    RateMismatch {
        sound: u32,
    },
    /// A sound has a channel count other than the scene's or one.
    ChannelMismatch {
        sound: u32,
    },
    /// An event names a sound that does not exist.
    UnknownSound {
        event: usize,
    },
    /// An event's gain is not a finite number.
    NotFinite {
        event: usize,
    },
    /// A loop of zero frames.
    ZeroLoop,
}

impl std::fmt::Display for SceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SceneError::ZeroSampleRate => write!(f, "the scene's sample rate is zero"),
            SceneError::ZeroChannels => write!(f, "the scene's channel count is zero"),
            SceneError::RateMismatch { sound } => write!(f, "sound {sound} has a different sample rate than the scene"),
            SceneError::ChannelMismatch { sound } => write!(f, "sound {sound} is neither mono nor the scene's channel count"),
            SceneError::UnknownSound { event } => write!(f, "event {event} names a sound that does not exist"),
            SceneError::NotFinite { event } => write!(f, "event {event} has a gain that is not a finite number"),
            SceneError::ZeroLoop => write!(f, "the loop is zero frames long"),
        }
    }
}

impl std::error::Error for SceneError {}

/// Sounds and the events that play them. Immutable; share it with `Arc` and hand it to the audio thread whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    sample_rate: u32,
    channels: u16,
    sounds: Vec<Waveform>,
    events: Vec<SceneEvent>,
    release_frames: u32,
    loop_frames: Option<u64>,
}

impl Scene {
    /// A scene. Every sound must run at `sample_rate` and have `channels` channels or be mono (a mono sound plays on every channel at
    /// the same level). Events are sorted by frame (events on the same frame keep their order). `release_frames` is the fade-out of a
    /// gated voice; zero cuts it.
    pub fn new(
        sample_rate: u32,
        channels: u16,
        sounds: Vec<Waveform>,
        mut events: Vec<SceneEvent>,
        release_frames: u32,
    ) -> Result<Scene, SceneError> {
        if sample_rate == 0 {
            return Err(SceneError::ZeroSampleRate);
        }
        if channels == 0 {
            return Err(SceneError::ZeroChannels);
        }
        for (i, s) in sounds.iter().enumerate() {
            let sound = i as u32;
            if s.sample_rate() != sample_rate {
                return Err(SceneError::RateMismatch { sound });
            }
            if s.channels() != channels && s.channels() != 1 {
                return Err(SceneError::ChannelMismatch { sound });
            }
        }
        for (i, e) in events.iter().enumerate() {
            if e.sound as usize >= sounds.len() {
                return Err(SceneError::UnknownSound { event: i });
            }
            if !e.gain.is_finite() {
                return Err(SceneError::NotFinite { event: i });
            }
        }
        events.sort_by_key(|e| e.at);
        Ok(Scene { sample_rate, channels, sounds, events, release_frames, loop_frames: None })
    }

    /// Makes the scene repeat every `frames` frames: when the cursor reaches the end it returns to frame 0, and voices that are sounding
    /// carry on across the wrap. Events at or past `frames` never play.
    pub fn with_loop(mut self, frames: u64) -> Result<Scene, SceneError> {
        if frames == 0 {
            return Err(SceneError::ZeroLoop);
        }
        self.loop_frames = Some(frames);
        Ok(self)
    }

    /// The loop length in frames, if the scene repeats.
    pub fn loop_frames(&self) -> Option<u64> {
        self.loop_frames
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn sounds(&self) -> &[Waveform] {
        &self.sounds
    }

    /// The events, sorted by frame.
    pub fn events(&self) -> &[SceneEvent] {
        &self.events
    }

    pub fn release_frames(&self) -> u32 {
        self.release_frames
    }

    /// The frame after the last sample any event can make: the length that holds everything, tails included.
    pub fn end_frame(&self) -> u64 {
        let release = u64::from(self.release_frames);
        self.events
            .iter()
            .map(|e| {
                let len = self.sounds[e.sound as usize].frames() as u64;
                e.at + match e.gate_frames {
                    Some(g) => len.min(g.max(1) + release),
                    None => len,
                }
            })
            .max()
            .unwrap_or(0)
    }
}

/// A voice's tag when it was started by a scene event rather than a live press.
pub const NO_TAG: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
struct Voice {
    active: bool,
    sound: u32,
    /// The next frame of the sound to play.
    pos: u64,
    gain: f32,
    /// How many frames of the sound play before the fade-out begins (`u64::MAX`: never).
    release_after: u64,
    /// A live voice that plays until [`SceneRenderer::release`].
    held: bool,
    tag: u32,
    /// Start order, to find the oldest voice.
    serial: u64,
}

const IDLE: Voice = Voice { active: false, sound: 0, pos: 0, gain: 0.0, release_after: u64::MAX, held: false, tag: NO_TAG, serial: 0 };

/// How many ended tagged voices a renderer remembers between calls to [`SceneRenderer::drain_ended`].
const ENDED_CAPACITY: usize = 64;

/// Mixes a [`Scene`] block by block.
pub struct SceneRenderer {
    scene: Arc<Scene>,
    cursor: u64,
    next_event: usize,
    voices: Vec<Voice>,
    serial: u64,
    ended: [u32; ENDED_CAPACITY],
    ended_len: usize,
}

impl SceneRenderer {
    pub fn new(scene: Arc<Scene>) -> SceneRenderer {
        SceneRenderer { scene, cursor: 0, next_event: 0, voices: vec![IDLE; MAX_VOICES], serial: 0, ended: [NO_TAG; ENDED_CAPACITY], ended_len: 0 }
    }

    pub fn scene(&self) -> &Arc<Scene> {
        &self.scene
    }

    /// The frame the next block starts on (inside the loop, for a looping scene).
    pub fn cursor(&self) -> u64 {
        self.cursor
    }

    /// How many voices are sounding.
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }

    /// Nothing is sounding and no event is left. A looping scene is never finished.
    pub fn is_finished(&self) -> bool {
        self.scene.loop_frames.is_none() && self.next_event >= self.scene.events.len() && self.active_voices() == 0
    }

    /// Moves to `frame`: every voice stops, and events from `frame` on are still to come.
    pub fn seek(&mut self, frame: u64) {
        self.voices.fill(IDLE);
        self.locate(frame);
    }

    /// Moves to `frame` and lets the voices that are sounding finish. In a looping scene `frame` wraps into the loop.
    pub fn locate(&mut self, frame: u64) {
        let frame = match self.scene.loop_frames {
            Some(l) => frame % l,
            None => frame,
        };
        self.cursor = frame;
        self.next_event = self.scene.events.partition_point(|e| e.at < frame);
    }

    /// Swaps the scene for `scene` and starts at `cursor`. Every voice stops. Returns the old scene, so the caller can drop it where
    /// dropping is allowed.
    pub fn replace_scene(&mut self, scene: Arc<Scene>, cursor: u64) -> Arc<Scene> {
        self.voices.fill(IDLE);
        self.ended_len = 0;
        let old = std::mem::replace(&mut self.scene, scene);
        self.locate(cursor);
        old
    }

    /// Starts `sound` of the scene now, with `tag` to find it again. A `gated` voice plays until [`release`](Self::release) and then
    /// fades out over the scene's release; one that is not gated plays to its end. `false` if the scene has no such sound.
    pub fn press(&mut self, sound: u32, gain: f32, gated: bool, tag: u32) -> bool {
        if sound as usize >= self.scene.sounds.len() || !gain.is_finite() {
            return false;
        }
        let slot = self.free_slot();
        self.serial += 1;
        self.voices[slot] = Voice { active: true, sound, pos: 0, gain, release_after: u64::MAX, held: gated, tag, serial: self.serial };
        true
    }

    /// Begins the fade-out of every held voice with `tag`. Returns how many it released.
    pub fn release(&mut self, tag: u32) -> usize {
        let mut n = 0;
        for v in self.voices.iter_mut().filter(|v| v.active && v.held && v.tag == tag) {
            v.held = false;
            v.release_after = v.pos;
            n += 1;
        }
        n
    }

    /// Stops every voice at once.
    pub fn stop_all(&mut self) {
        for i in 0..self.voices.len() {
            let v = self.voices[i];
            if v.active {
                self.note_ended(v.tag);
            }
        }
        self.voices.fill(IDLE);
    }

    /// Calls `f` with the tag of each tagged voice that ended since the last call, oldest first. Allocation-free.
    pub fn drain_ended(&mut self, mut f: impl FnMut(u32)) {
        for tag in &self.ended[..self.ended_len] {
            f(*tag);
        }
        self.ended_len = 0;
    }

    fn note_ended(&mut self, tag: u32) {
        if tag != NO_TAG && self.ended_len < ENDED_CAPACITY {
            self.ended[self.ended_len] = tag;
            self.ended_len += 1;
        }
    }

    fn free_slot(&mut self) -> usize {
        match self.voices.iter().position(|v| !v.active) {
            Some(i) => i,
            None => {
                let i = self.voices.iter().enumerate().min_by_key(|(_, v)| v.serial).map(|(i, _)| i).unwrap_or(0);
                let tag = self.voices[i].tag;
                self.note_ended(tag);
                i
            }
        }
    }

    fn start(&mut self, ev: SceneEvent) {
        let slot = self.free_slot();
        self.serial += 1;
        let release_after = match ev.gate_frames {
            Some(g) => g.max(1),
            None => u64::MAX,
        };
        self.voices[slot] =
            Voice { active: true, sound: ev.sound, pos: 0, gain: ev.gain, release_after, held: false, tag: NO_TAG, serial: self.serial };
    }

    /// Fills `out` (interleaved, `scene.channels()` per frame; a trailing partial frame is silenced) and advances. Scene events start on
    /// their frames and a looping scene wraps. Allocation-free and lock-free.
    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let ch = usize::from(self.scene.channels);
        let total = out.len() / ch;
        let mut done = 0usize;
        while done < total {
            let loop_end = self.scene.loop_frames;
            while self.next_event < self.scene.events.len() && self.scene.events[self.next_event].at <= self.cursor {
                let ev = self.scene.events[self.next_event];
                self.start(ev);
                self.next_event += 1;
            }
            let mut seg = total - done;
            if let Some(next) = self.scene.events.get(self.next_event) {
                seg = seg.min((next.at - self.cursor) as usize);
            }
            if let Some(l) = loop_end {
                seg = seg.min((l - self.cursor) as usize);
            }
            self.mix_segment(&mut out[done * ch..(done + seg) * ch], seg);
            self.cursor += seg as u64;
            done += seg;
            if let Some(l) = loop_end
                && self.cursor >= l
            {
                self.cursor = 0;
                self.next_event = 0;
            }
        }
    }

    /// Fills `out` with the voices that are sounding and nothing else: the cursor stays and no scene event starts. This is a stopped
    /// transport, where live presses still sound, and the tail of a scene that was swapped out.
    pub fn render_voices(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let ch = usize::from(self.scene.channels);
        let total = out.len() / ch;
        self.mix_segment(&mut out[..total * ch], total);
    }

    fn mix_segment(&mut self, out: &mut [f32], seg: usize) {
        let ch = usize::from(self.scene.channels);
        let release = u64::from(self.scene.release_frames);
        for vi in 0..self.voices.len() {
            let mut v = self.voices[vi];
            if !v.active {
                continue;
            }
            let sound = &self.scene.sounds[v.sound as usize];
            let src = sound.samples();
            let src_ch = usize::from(sound.channels());
            let remaining = (sound.frames() as u64).saturating_sub(v.pos);
            let mut n = (seg as u64).min(remaining) as usize;
            let mut ended = (n as u64) == remaining;
            let limit = n;
            for i in 0..limit {
                let p = v.pos + i as u64;
                let mut g = v.gain;
                if p >= v.release_after {
                    let k = p - v.release_after;
                    if k >= release {
                        n = i;
                        ended = true;
                        break;
                    }
                    g *= (release - k) as f32 / release as f32;
                }
                let at = p as usize * src_ch;
                let dst = &mut out[i * ch..(i + 1) * ch];
                if src_ch == ch {
                    for (d, s) in dst.iter_mut().zip(&src[at..at + ch]) {
                        *d += s * g;
                    }
                } else {
                    let s = src[at] * g;
                    for d in dst.iter_mut() {
                        *d += s;
                    }
                }
            }
            v.pos += n as u64;
            if ended {
                v.active = false;
                self.note_ended(v.tag);
            }
            self.voices[vi] = v;
        }
    }
}

/// Renders `frames` frames of `scene` from its start, with the same mixer a device callback uses.
pub fn render_offline(scene: &Arc<Scene>, frames: usize) -> Waveform {
    let ch = usize::from(scene.channels());
    let mut renderer = SceneRenderer::new(scene.clone());
    let mut samples = vec![0.0f32; frames * ch];
    for block in samples.chunks_mut(4096 * ch) {
        renderer.render(block);
    }
    Waveform::new(scene.sample_rate(), scene.channels(), samples).expect("a valid rate, channel count and whole frames")
}

/// Renders the whole scene, ending on the frame the last voice ends on ([`Scene::end_frame`]).
pub fn render_to_end(scene: &Arc<Scene>) -> Waveform {
    render_offline(scene, scene.end_frame() as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(frames: usize, ch: u16, start: f32) -> Waveform {
        let n = frames * usize::from(ch);
        Waveform::new(48_000, ch, (0..n).map(|i| start + i as f32).collect::<Vec<f32>>()).unwrap()
    }

    fn scene(events: Vec<SceneEvent>, release: u32) -> Arc<Scene> {
        Arc::new(Scene::new(48_000, 1, vec![ramp(4, 1, 1.0), ramp(3, 1, 100.0)], events, release).unwrap())
    }

    #[test]
    fn events_start_on_their_exact_frame_and_sum() {
        let s = scene(vec![SceneEvent::new(2, 0), SceneEvent::new(4, 1)], 0);
        let w = render_offline(&s, 9);
        // sound 0 = 1,2,3,4 from frame 2; sound 1 = 100,101,102 from frame 4.
        assert_eq!(w.samples(), &[0.0, 0.0, 1.0, 2.0, 3.0 + 100.0, 4.0 + 101.0, 102.0, 0.0, 0.0]);
    }

    #[test]
    fn the_block_size_never_changes_a_sample() {
        let events: Vec<SceneEvent> = (0..40).map(|i| SceneEvent::new(i * 3, (i % 2) as u32).with_gain(0.5 + i as f32 * 0.01)).collect();
        let s = scene(events, 0);
        let whole = render_offline(&s, 150);
        for block in [1usize, 2, 3, 7, 64, 149] {
            let mut r = SceneRenderer::new(s.clone());
            let mut got = Vec::new();
            let mut left = 150;
            while left > 0 {
                let n = block.min(left);
                let mut b = vec![0.0; n];
                r.render(&mut b);
                got.extend(b);
                left -= n;
            }
            assert_eq!(got, whole.samples(), "block size {block}");
        }
    }

    #[test]
    fn gain_scales_and_mono_plays_on_every_channel() {
        let s = Arc::new(Scene::new(48_000, 2, vec![ramp(2, 1, 1.0)], vec![SceneEvent::new(0, 0).with_gain(0.5)], 0).unwrap());
        assert_eq!(render_offline(&s, 3).samples(), &[0.5, 0.5, 1.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_stereo_sound_keeps_its_channels() {
        let s = Arc::new(Scene::new(48_000, 2, vec![ramp(2, 2, 1.0)], vec![SceneEvent::new(1, 0)], 0).unwrap());
        assert_eq!(render_offline(&s, 3).samples(), &[0.0, 0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn a_gate_fades_out_over_the_release() {
        let long = Waveform::new(48_000, 1, vec![1.0; 100]).unwrap();
        let s = Arc::new(Scene::new(48_000, 1, vec![long], vec![SceneEvent::new(0, 0).with_gate(10)], 4).unwrap());
        let w = render_offline(&s, 20);
        let want: Vec<f32> = (0..20)
            .map(|i| {
                if i < 10 {
                    1.0
                } else if i < 14 {
                    (4 - (i - 10)) as f32 / 4.0
                } else {
                    0.0
                }
            })
            .collect();
        assert_eq!(w.samples(), &want[..]);
        assert_eq!(s.end_frame(), 14);
    }

    #[test]
    fn a_zero_release_cuts_the_gate() {
        let long = Waveform::new(48_000, 1, vec![1.0; 100]).unwrap();
        let s = Arc::new(Scene::new(48_000, 1, vec![long], vec![SceneEvent::new(0, 0).with_gate(3)], 0).unwrap());
        assert_eq!(render_offline(&s, 6).samples(), &[1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_gate_longer_than_the_sound_just_plays_it() {
        let s = scene(vec![SceneEvent::new(0, 0).with_gate(1000)], 8);
        assert_eq!(render_offline(&s, 5).samples(), &[1.0, 2.0, 3.0, 4.0, 0.0]);
        assert_eq!(s.end_frame(), 4);
    }

    #[test]
    fn end_frame_holds_the_last_tail_and_render_to_end_uses_it() {
        let s = scene(vec![SceneEvent::new(10, 0), SceneEvent::new(2, 1)], 0);
        assert_eq!(s.end_frame(), 14);
        assert_eq!(render_to_end(&s).frames(), 14);
        assert_eq!(scene(vec![], 0).end_frame(), 0);
    }

    #[test]
    fn the_oldest_voice_is_stolen_when_the_pool_is_full() {
        let long = Waveform::new(48_000, 1, vec![1.0; 1000]).unwrap();
        let events: Vec<SceneEvent> = (0..=MAX_VOICES as u64).map(|i| SceneEvent::new(i, 0)).collect();
        let s = Arc::new(Scene::new(48_000, 1, vec![long], events, 0).unwrap());
        let mut r = SceneRenderer::new(s);
        let mut b = vec![0.0; MAX_VOICES + 1];
        r.render(&mut b);
        assert_eq!(r.active_voices(), MAX_VOICES);
        // frame 64 sums 64 voices (the 65th started and stole the first).
        assert_eq!(b[MAX_VOICES], MAX_VOICES as f32);
    }

    #[test]
    fn seek_drops_voices_and_replays_later_events() {
        let s = scene(vec![SceneEvent::new(0, 0), SceneEvent::new(10, 1)], 0);
        let mut r = SceneRenderer::new(s);
        let mut b = vec![0.0; 2];
        r.render(&mut b);
        assert_eq!(r.active_voices(), 1);
        r.seek(10);
        assert_eq!(r.active_voices(), 0);
        let mut b = vec![0.0; 4];
        r.render(&mut b);
        assert_eq!(b, vec![100.0, 101.0, 102.0, 0.0]);
        assert!(r.is_finished());
        assert_eq!(r.cursor(), 14);
    }

    #[test]
    fn bad_scenes_are_errors() {
        let w = ramp(2, 1, 0.0);
        assert_eq!(Scene::new(0, 1, vec![], vec![], 0), Err(SceneError::ZeroSampleRate));
        assert_eq!(Scene::new(48_000, 0, vec![], vec![], 0), Err(SceneError::ZeroChannels));
        assert_eq!(Scene::new(44_100, 1, vec![w.clone()], vec![], 0), Err(SceneError::RateMismatch { sound: 0 }));
        assert_eq!(Scene::new(48_000, 2, vec![ramp(2, 3, 0.0)], vec![], 0), Err(SceneError::ChannelMismatch { sound: 0 }));
        assert_eq!(Scene::new(48_000, 1, vec![w.clone()], vec![SceneEvent::new(0, 1)], 0), Err(SceneError::UnknownSound { event: 0 }));
        assert_eq!(Scene::new(48_000, 1, vec![w], vec![SceneEvent::new(0, 0).with_gain(f32::NAN)], 0), Err(SceneError::NotFinite { event: 0 }));
    }

    #[test]
    fn events_are_sorted_and_keep_their_order_on_a_tie() {
        let s = scene(vec![SceneEvent::new(5, 0), SceneEvent::new(1, 1), SceneEvent::new(5, 1)], 0);
        let order: Vec<(u64, u32)> = s.events().iter().map(|e| (e.at, e.sound)).collect();
        assert_eq!(order, vec![(1, 1), (5, 0), (5, 1)]);
    }
}
