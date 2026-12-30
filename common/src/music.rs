//! Audio levels to colour, with the flash limit every frame goes through. Experimental.

use serde::{Deserialize, Serialize};

use crate::Color;

pub const MIN_BRIGHTNESS: u8 = 10;
pub const MAX_BRIGHTNESS: u8 = 80;
/// Per frame. Under the 10% change that counts as a flash, so it cannot strobe at any speed.
pub const MAX_BRIGHTNESS_STEP: u8 = 8;
pub const MAX_HUE_STEP: u16 = 12;
pub const MAX_SATURATION_STEP: u8 = 10;
/// Time between frames the apps send.
pub const FRAME_MILLIS: u64 = 120;
/// Quiet frames in a row (about 5 seconds) before silence is reported.
pub const SILENT_STEPS: u32 = 42;

const SATURATION: u8 = 90;
/// Level held while the art gives a colour but there is no audio to follow.
const ART_BRIGHTNESS: u8 = 45;
/// Quiet frames (about 1 second) before holding that level: music has short gaps.
const ART_STEPS: u32 = 8;
/// RMS below this is silence.
const SILENCE: f32 = 0.003;
/// The loudness that counts as full is never lower than this.
const QUIETEST_PEAK: f32 = 0.05;

/// RMS level of each band, 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Bands {
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
}

/// One colour for every light in a sync session. It never carries audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorFrame {
    /// 0 to 359.
    pub hue: u16,
    /// 0 to 100.
    pub saturation: u8,
    /// 1 to 100.
    pub brightness: u8,
}

/// A frame and its position in the session, so that late ones can be dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncFrame {
    pub seq: u64,
    pub hue: u16,
    pub saturation: u8,
    pub brightness: u8,
}

impl SyncFrame {
    pub fn color(self) -> Option<ColorFrame> {
        let valid =
            self.hue < 360 && self.saturation <= 100 && (1..=100).contains(&self.brightness);
        valid.then_some(ColorFrame {
            hue: self.hue,
            saturation: self.saturation,
            brightness: self.brightness,
        })
    }
}

/// A started sync session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSession {
    pub session: u64,
    /// Ids of the lights that follow it.
    pub lights: Vec<String>,
}

/// `next`, moved no further from `previous` than one step allows.
pub fn limit(previous: ColorFrame, next: ColorFrame) -> ColorFrame {
    let near =
        |from: u8, to: u8, step: u8| to.clamp(from.saturating_sub(step), from.saturating_add(step));
    // The short way around the circle.
    let turn = (i32::from(next.hue) - i32::from(previous.hue) + 540).rem_euclid(360) - 180;
    let step = i32::from(MAX_HUE_STEP);
    ColorFrame {
        hue: (i32::from(previous.hue) + turn.clamp(-step, step)).rem_euclid(360) as u16,
        saturation: near(previous.saturation, next.saturation, MAX_SATURATION_STEP),
        brightness: near(previous.brightness, next.brightness, MAX_BRIGHTNESS_STEP),
    }
}

/// What a session starts from, before its first frame.
pub fn first_frame(next: ColorFrame) -> ColorFrame {
    let dim = ColorFrame {
        brightness: MIN_BRIGHTNESS,
        ..next
    };
    limit(dim, next)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    pub frame: ColorFrame,
    /// Band levels relative to the recent loudest, 0 to 1, for a preview.
    pub levels: Bands,
    pub silent: bool,
}

/// Turns band levels into smoothed colours: low sounds are red, high ones blue.
#[derive(Debug, Clone)]
pub struct Mapper {
    peak: f32,
    hue: f32,
    brightness: f32,
    last: ColorFrame,
    quiet: u32,
}

impl Default for Mapper {
    fn default() -> Self {
        Self {
            peak: QUIETEST_PEAK,
            hue: 0.0,
            brightness: f32::from(MIN_BRIGHTNESS),
            last: ColorFrame {
                hue: 0,
                saturation: SATURATION,
                brightness: MIN_BRIGHTNESS,
            },
            quiet: 0,
        }
    }
}

impl Mapper {
    pub fn step(&mut self, bands: Bands) -> Step {
        self.step_tinted(bands, None)
    }

    /// Like `step`, but with `tint` as the colour: the audio then only drives the brightness,
    /// and without audio the colour is held gently.
    pub fn step_tinted(&mut self, bands: Bands, tint: Option<Color>) -> Step {
        let clean = |level: f32| {
            if level.is_finite() {
                level.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let (bass, mid, treble) = (clean(bands.bass), clean(bands.mid), clean(bands.treble));
        let loudest = bass.max(mid).max(treble);
        let heard = loudest >= SILENCE;
        self.quiet = if heard {
            0
        } else {
            self.quiet.saturating_add(1)
        };
        self.peak = loudest.max(self.peak * 0.995).max(QUIETEST_PEAK);
        let level = |band: f32| if heard { band / self.peak } else { 0.0 };
        let levels = Bands {
            bass: level(bass),
            mid: level(mid),
            treble: level(treble),
        };

        if heard && tint.is_none() {
            // 0 to 240 degrees, so it never wraps from one end to the other.
            let target = (mid * 120.0 + treble * 240.0) / (bass + mid + treble);
            self.hue += (target - self.hue) * 0.25;
        }
        let span = f32::from(MAX_BRIGHTNESS - MIN_BRIGHTNESS);
        let target = if tint.is_some() && self.quiet >= ART_STEPS {
            f32::from(ART_BRIGHTNESS)
        } else {
            f32::from(MIN_BRIGHTNESS) + span * level(loudest)
        };
        // Rises faster than it falls.
        let speed = if target > self.brightness { 0.5 } else { 0.2 };
        self.brightness += (target - self.brightness) * speed;

        self.last = limit(
            self.last,
            ColorFrame {
                hue: tint.map_or(self.hue.round() as u16 % 360, |tint| tint.hue),
                saturation: tint.map_or(SATURATION, |tint| tint.saturation),
                brightness: self.brightness.round() as u8,
            },
        );
        Step {
            frame: self.last,
            levels,
            silent: self.quiet >= SILENT_STEPS,
        }
    }
}

/// Splits mono samples into bass (under 250 Hz), mid and treble (over 4 kHz) levels.
#[derive(Debug, Clone)]
pub struct Analyzer {
    low: f32,
    high: f32,
    low_weight: f32,
    high_weight: f32,
    sums: [f32; 3],
    count: u32,
    window: u32,
}

impl Analyzer {
    pub fn new(sample_rate: u32) -> Self {
        let weight =
            |cutoff: f32| 1.0 - (-std::f32::consts::TAU * cutoff / sample_rate as f32).exp();
        Self {
            low: 0.0,
            high: 0.0,
            low_weight: weight(250.0),
            high_weight: weight(4_000.0),
            sums: [0.0; 3],
            count: 0,
            window: (sample_rate / 20).max(1),
        }
    }

    /// The levels, every 50 milliseconds of samples. Nothing else is kept.
    pub fn push(&mut self, sample: f32) -> Option<Bands> {
        self.low += (sample - self.low) * self.low_weight;
        self.high += (sample - self.high) * self.high_weight;
        let parts = [self.low, self.high - self.low, sample - self.high];
        for (sum, part) in self.sums.iter_mut().zip(parts) {
            *sum += part * part;
        }
        self.count += 1;
        if self.count < self.window {
            return None;
        }
        let [bass, mid, treble] = self.sums.map(|sum| (sum / self.count as f32).sqrt());
        self.sums = [0.0; 3];
        self.count = 0;
        Some(Bands { bass, mid, treble })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: Bands = Bands {
        bass: 0.5,
        mid: 0.0,
        treble: 0.0,
    };
    const HIGH: Bands = Bands {
        bass: 0.0,
        mid: 0.0,
        treble: 0.5,
    };
    const QUIET: Bands = Bands {
        bass: 0.0,
        mid: 0.0,
        treble: 0.0,
    };

    fn within_limit(a: ColorFrame, b: ColorFrame) {
        assert!(
            a.brightness.abs_diff(b.brightness) <= MAX_BRIGHTNESS_STEP,
            "{a:?} {b:?}"
        );
        assert!(
            a.saturation.abs_diff(b.saturation) <= MAX_SATURATION_STEP,
            "{a:?} {b:?}"
        );
        let hue = a.hue.abs_diff(b.hue);
        assert!(hue.min(360 - hue) <= MAX_HUE_STEP, "{a:?} {b:?}");
    }

    #[test]
    fn alternating_audio_never_strobes() {
        let mut mapper = Mapper::default();
        let mut last = mapper.step(QUIET).frame;
        for n in 0..200 {
            let next = mapper.step([LOUD, QUIET, HIGH][n % 3]).frame;
            within_limit(last, next);
            assert!((MIN_BRIGHTNESS..=MAX_BRIGHTNESS).contains(&next.brightness));
            last = next;
        }
    }

    #[test]
    fn bass_is_warm_and_treble_is_cold() {
        let settle = |bands| {
            let mut mapper = Mapper::default();
            (0..100).map(|_| mapper.step(bands)).last().unwrap()
        };
        assert!(settle(LOUD).frame.hue < 30);
        assert!(settle(HIGH).frame.hue > 210);
        assert!(settle(LOUD).frame.brightness > 60);
    }

    #[test]
    fn sustained_silence_is_reported_and_never_switches_off() {
        let mut mapper = Mapper::default();
        for _ in 0..20 {
            mapper.step(LOUD);
        }
        for _ in 1..SILENT_STEPS {
            assert!(!mapper.step(QUIET).silent);
        }
        let step = mapper.step(QUIET);
        assert!(step.silent);
        assert_eq!(step.frame.brightness, MIN_BRIGHTNESS);
        assert!(!mapper.step(LOUD).silent);
    }

    #[test]
    fn a_tint_gives_the_colour_and_is_held_gently_without_audio() {
        let blue = Some(Color {
            hue: 240,
            saturation: 80,
        });
        let mut mapper = Mapper::default();
        let mut last = mapper.step_tinted(QUIET, blue).frame;
        for _ in 0..60 {
            let next = mapper.step_tinted(QUIET, blue).frame;
            within_limit(last, next);
            last = next;
        }
        assert_eq!((last.hue, last.saturation, last.brightness), (240, 80, 45));
        let loud = (0..40)
            .map(|_| mapper.step_tinted(LOUD, blue))
            .last()
            .unwrap();
        assert_eq!(loud.frame.hue, 240);
        assert!(loud.frame.brightness > 60);
    }

    #[test]
    fn a_jump_is_cut_to_one_step_the_short_way_around() {
        let from = ColorFrame {
            hue: 355,
            saturation: 90,
            brightness: 10,
        };
        let to = ColorFrame {
            hue: 100,
            saturation: 0,
            brightness: 100,
        };
        let next = limit(from, to);
        within_limit(from, next);
        assert_eq!(next.hue, (355 + MAX_HUE_STEP) % 360);
        let back = limit(ColorFrame { hue: 2, ..from }, ColorFrame { hue: 300, ..to });
        assert_eq!(back.hue, 362 - MAX_HUE_STEP);
    }

    #[test]
    fn the_analyzer_separates_the_bands() {
        let rate = 48_000;
        let levels = |frequency: f32| {
            let mut analyzer = Analyzer::new(rate);
            let tone = (0..rate)
                .map(|n| (std::f32::consts::TAU * frequency * n as f32 / rate as f32).sin());
            tone.filter_map(|sample| analyzer.push(sample))
                .last()
                .unwrap()
        };
        let low = levels(60.0);
        assert!(low.bass > low.mid && low.bass > low.treble, "{low:?}");
        let middle = levels(1_000.0);
        assert!(
            middle.mid > middle.bass && middle.mid > middle.treble,
            "{middle:?}"
        );
        let high = levels(12_000.0);
        assert!(
            high.treble > high.bass && high.treble > high.mid,
            "{high:?}"
        );
    }
}
