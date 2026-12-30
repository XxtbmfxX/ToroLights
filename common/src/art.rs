//! What the phone is playing, and the colour that goes with it: the album art, or the title when
//! there is none. Pure logic; `MusicPlugin.kt` reads the media session. Nothing here is logged.

use std::collections::HashMap;

use crate::Color;

/// Silence tolerated before letting go of a song's colour: some apps pause between songs.
const QUIET_MS: u64 = 4_000;
/// Wait for the art of a new song: it usually arrives after the title.
const ART_WAIT_MS: u64 = 2_500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Playing,
    Silent,
    /// Notification access is missing.
    NoPermission,
    /// No answer yet.
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub status: Status,
    /// App, title and artist: identifies the song.
    pub song: String,
    /// Fingerprint of the art; 0 means none.
    pub art: i32,
}

/// Reads the six lines `CaptureService.kt` reports: state (OK, SIN_PERMISO, SIN_SESION, ERROR,
/// PENDIENTE), package, title, artist, playing (1/0) and art fingerprint. Anything else is
/// silence.
pub fn parse_info(text: &str) -> Info {
    let lines: Vec<&str> = text.split('\n').collect();
    let status = match lines[..] {
        ["OK", _, _, _, "1", _] => Status::Playing,
        ["SIN_PERMISO", ..] => Status::NoPermission,
        ["PENDIENTE", ..] => Status::Pending,
        _ => Status::Silent,
    };
    let playing = status == Status::Playing;
    Info {
        status,
        song: if playing {
            lines[1..4].join("\n")
        } else {
            String::new()
        },
        art: if playing {
            lines[5].parse().unwrap_or(0)
        } else {
            0
        },
    }
}

/// The colour of what is playing, without flicker between songs.
#[derive(Debug, Clone, Default)]
pub struct NowPlaying {
    denied: bool,
    playing: bool,
    tint: Option<Color>,
    song: String,
    song_since: u64,
    /// Song and art that `tint` came from.
    tinted_song: String,
    tinted_art: i32,
    from_art: bool,
    last_heard: u64,
}

impl NowPlaying {
    pub fn denied(&self) -> bool {
        self.denied
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn tint(&self) -> Option<Color> {
        self.tint
    }

    /// `art` (ARGB pixels) is only asked for when there is a new one.
    pub fn update(&mut self, info: &Info, now: u64, art: impl FnOnce() -> Option<Vec<u32>>) {
        if info.status == Status::Pending {
            return;
        }
        self.denied = info.status == Status::NoPermission;
        if info.status != Status::Playing {
            // A revoked permission stops at once.
            if self.denied || now.saturating_sub(self.last_heard) >= QUIET_MS {
                *self = Self {
                    denied: self.denied,
                    ..Self::default()
                };
            }
            return;
        }
        if !self.playing || self.song != info.song {
            self.song.clone_from(&info.song);
            self.song_since = now;
        }
        self.playing = true;
        self.last_heard = now;

        if info.art != 0 {
            if info.art != self.tinted_art {
                let tint = art().and_then(|pixels| art_color(&pixels));
                if tint.is_some() {
                    self.tint = tint;
                    self.tinted_song.clone_from(&info.song);
                }
                self.from_art = tint.is_some();
                self.tinted_art = info.art;
            } else if self.from_art {
                // Another song of the same record.
                self.tinted_song.clone_from(&info.song);
            }
        }
        let waited = now.saturating_sub(self.song_since) >= ART_WAIT_MS;
        if (self.tint.is_none() || self.tinted_song != info.song) && waited {
            self.tint = Some(title_color(&info.song));
            self.tinted_song.clone_from(&info.song);
            self.tinted_art = info.art;
            self.from_art = false;
        }
    }
}

/// The most relevant colour of the art that is not nearly black.
fn art_color(pixels: &[u32]) -> Option<Color> {
    let colors = dominant_colors(pixels, 3);
    let value = |c: &u32| (c >> 16 & 255).max(c >> 8 & 255).max(c & 255);
    let rgb = colors.iter().find(|c| value(c) >= 48).or(colors.first())?;
    let [_, r, g, b] = rgb.to_be_bytes().map(f32::from);
    let max = r.max(g).max(b);
    let span = max - r.min(g).min(b);
    let sextant = if span == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / span).rem_euclid(6.0)
    } else if max == g {
        (b - r) / span + 2.0
    } else {
        (r - g) / span + 4.0
    };
    Some(Color {
        hue: (sextant * 60.0).round() as u16 % 360,
        saturation: if max == 0.0 {
            0
        } else {
            (span / max * 100.0).round() as u8
        },
    })
}

/// A stable colour for a title (FNV-1a).
fn title_color(song: &str) -> Color {
    let hash = song.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    Color {
        hue: (hash % 360) as u16,
        saturation: 80,
    }
}

/// Up to `n` distinct dominant colours (0xRRGGBB) of an ARGB image, most relevant first.
/// Relevance is `count × (0.5 + saturation)`, so a large grey background does not hide a vivid
/// accent. Colours closer than 48 in RGB are one. Nearly transparent pixels are ignored.
pub fn dominant_colors(pixels: &[u32], n: usize) -> Vec<u32> {
    const MIN_DISTANCE_SQ: i32 = 48 * 48;

    // bucket -> (count, sum of r, g, b)
    let mut buckets: HashMap<(u8, u8, u8), (u32, [u64; 3])> = HashMap::new();
    for &p in pixels {
        if ((p >> 24) as u8) < 128 {
            continue;
        }
        let (r, g, b) = ((p >> 16) as u8, (p >> 8) as u8, p as u8);
        let entry = buckets
            .entry((r >> 4, g >> 4, b >> 4))
            .or_insert((0, [0; 3]));
        entry.0 += 1;
        entry.1[0] += u64::from(r);
        entry.1[1] += u64::from(g);
        entry.1[2] += u64::from(b);
    }

    let mut candidates: Vec<([u8; 3], f64)> = buckets
        .values()
        .map(|(count, sum)| {
            let c = u64::from(*count);
            let color = [(sum[0] / c) as u8, (sum[1] / c) as u8, (sum[2] / c) as u8];
            let max = f64::from(color.iter().copied().max().unwrap_or(0));
            let min = f64::from(color.iter().copied().min().unwrap_or(0));
            let saturation = if max == 0.0 { 0.0 } else { (max - min) / max };
            (color, f64::from(*count) * (0.5 + saturation))
        })
        .collect();
    // Ties break by colour, so the result does not depend on the map order.
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));

    let mut picked: Vec<[u8; 3]> = Vec::new();
    for (color, _) in candidates {
        if picked.len() == n {
            break;
        }
        let far_enough = picked.iter().all(|p| {
            let d: i32 = (0..3)
                .map(|i| (i32::from(p[i]) - i32::from(color[i])).pow(2))
                .sum();
            d >= MIN_DISTANCE_SQ
        });
        if far_enough {
            picked.push(color);
        }
    }
    picked
        .into_iter()
        .map(|[r, g, b]| (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(song: &str, art: i32) -> Info {
        parse_info(&format!("OK\ncom.x\n{song}\nArtist\n1\n{art}"))
    }

    fn silent() -> Info {
        parse_info("SIN_SESION\n\n\n\n0\n0")
    }

    fn solid(argb: u32) -> Option<Vec<u32>> {
        Some(vec![argb; 1024])
    }

    fn hue(now: &NowPlaying) -> u16 {
        now.tint().expect("tint").hue
    }

    #[test]
    fn the_art_gives_the_colour_and_is_read_once() {
        let mut now = NowPlaying::default();
        now.update(&playing("A", 5), 0, || solid(0xffff_0000));
        assert_eq!((now.playing(), hue(&now)), (true, 0));
        now.update(&playing("A", 5), 1_000, || panic!("already read"));
        now.update(&playing("B", 7), 2_000, || solid(0xff00_00ff));
        assert_eq!(hue(&now), 240);
    }

    #[test]
    fn a_gap_between_songs_does_not_flicker() {
        let mut now = NowPlaying::default();
        now.update(&playing("A", 5), 0, || solid(0xffff_0000));
        now.update(&silent(), 3_999, || None);
        assert!(now.playing() && now.tint().is_some());
        now.update(&silent(), 4_000, || None);
        assert!(!now.playing() && now.tint().is_none());
    }

    #[test]
    fn unreadable_art_never_keeps_the_previous_songs_colour() {
        let mut now = NowPlaying::default();
        now.update(&playing("A", 5), 0, || solid(0xffff_0000));
        for step in 1..8 {
            now.update(&playing("B", 7), step * 500, || solid(0));
        }
        assert_eq!(now.tint(), Some(title_color("com.x\nB\nArtist")));
    }

    #[test]
    fn without_art_the_title_decides_after_a_wait_and_late_art_wins() {
        let mut now = NowPlaying::default();
        now.update(&playing("A", 0), 90_000, || None);
        assert!(now.playing() && now.tint().is_none());
        now.update(&playing("A", 0), 92_500, || None);
        assert!(now.tint().is_some());
        now.update(&playing("A", 9), 93_000, || solid(0xff00_ff00));
        assert_eq!(hue(&now), 120);
    }

    #[test]
    fn songs_of_one_record_keep_its_colour() {
        let mut now = NowPlaying::default();
        now.update(&playing("A", 5), 0, || solid(0xffff_0000));
        for step in 1..8 {
            now.update(&playing("B", 5), step * 1_000, || None);
        }
        assert_eq!(hue(&now), 0);
    }

    #[test]
    fn revoked_access_stops_at_once() {
        let mut now = NowPlaying::default();
        now.update(&playing("A", 5), 0, || solid(0xffff_0000));
        now.update(&parse_info("SIN_PERMISO\n\n\n\n0\n0"), 500, || None);
        assert!(now.denied() && !now.playing() && now.tint().is_none());
        now.update(&silent(), 1_000, || None);
        assert!(!now.denied());
    }

    #[test]
    fn odd_answers_count_as_silence() {
        for text in [
            "",
            "OK",
            "OK\nonly two",
            "ERROR\n\n\n\n0\n0",
            "ODD\n\n\n\n1\n0",
        ] {
            assert_eq!(parse_info(text).status, Status::Silent, "{text:?}");
        }
        assert_eq!(parse_info("OK\ncom.x\n\n\n1\n0").status, Status::Playing);
        assert_eq!(parse_info("PENDIENTE\n\n\n\n0\n0").status, Status::Pending);
    }

    #[test]
    fn dominant_colours_skip_transparency_and_favour_vivid_accents() {
        assert!(dominant_colors(&[], 3).is_empty());
        assert!(dominant_colors(&[0x00ff_ffff; 10], 3).is_empty());
        assert_eq!(dominant_colors(&[0xff0a_141e; 50], 3), [0x0a141e]);
        let mut image = vec![0xff80_8080; 100];
        image.extend(vec![0xffff_0000; 60]);
        image.extend(vec![0xff00_00ff; 60]);
        let colors = dominant_colors(&image, 2);
        assert!(!colors.contains(&0x808080), "{colors:?}");
        image.reverse();
        assert_eq!(colors, dominant_colors(&image, 2));
    }
}
