//! Wire types shared by the server and the app. The HTTP contract is in `docs/api.md`.

use std::collections::BTreeSet;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

pub mod art;
pub mod music;

pub const DEFAULT_PORT: u16 = 7420;

/// Absolute power state. There is no "toggle": repeating a request must be harmless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Online,
    Offline,
    /// The bulb rejects us: wrong local key or protocol version.
    AuthFailed,
}

/// Whether a colour bulb is showing white light or a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    White,
    Color,
}

/// Hue in degrees (0 to 359) and saturation in percent. Its value is the light's brightness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Color {
    pub hue: u16,
    pub saturation: u8,
}

/// What a light reports beyond power. An absent field means the light does not support it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attributes {
    /// 1 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u8>,
    /// 0 (warm) to 100 (cold).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
}

/// A partial change: only the fields that are present are changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<Power>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
}

impl LightState {
    /// Why the change cannot be applied to any light, or `None` if it can.
    pub fn problem(&self) -> Option<&'static str> {
        let white = self.temperature.is_some() || self.mode == Some(Mode::White);
        let colored = self.color.is_some() || self.mode == Some(Mode::Color);
        if *self == Self::default() {
            Some("nothing to change")
        } else if self.brightness.is_some_and(|b| !(1..=100).contains(&b)) {
            Some("brightness goes from 1 to 100")
        } else if self.temperature.is_some_and(|t| t > 100) {
            Some("temperature goes from 0 to 100")
        } else if self
            .color
            .is_some_and(|c| c.hue > 359 || c.saturation > 100)
        {
            Some("hue goes from 0 to 359 and saturation from 0 to 100")
        } else if white && colored {
            Some("white light and colour cannot be combined")
        } else {
            None
        }
    }
}

/// A named state that can be applied to lights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub state: LightState,
}

/// The user's scene is taken from the current state of this light.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveScene {
    pub light: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerKind {
    On,
    Off,
    /// Dims gradually from `time`, then switches off.
    Sleep,
    /// Rises gradually and reaches full brightness at `time`.
    Sunrise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

pub const MAX_TIMERS: usize = 32;
pub const MAX_FADE_MINUTES: u16 = 120;
pub const MAX_IN_MINUTES: u16 = 720;

/// What the user sets. Times are the server's local time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimerSpec {
    pub kind: TimerKind,
    /// Absent means every light.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    /// "HH:MM".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    /// Only for `sleep`, instead of `time`: minutes from now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_minutes: Option<u16>,
    /// Length of the fade, for `sleep` and `sunrise`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_minutes: Option<u16>,
    /// Empty means once.
    #[serde(default)]
    pub days: BTreeSet<Weekday>,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

/// Hour and minute of a "HH:MM" text.
pub fn clock_time(text: &str) -> Option<(i8, i8)> {
    let (hour, minute) = text.split_once(':')?;
    let part = |text: &str, max| {
        let digits = text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit());
        text.parse::<i8>().ok().filter(|n| digits && *n <= max)
    };
    Some((part(hour, 23)?, part(minute, 59)?))
}

impl TimerSpec {
    /// Why no timer can be made of this, or `None` if one can.
    pub fn problem(&self) -> Option<&'static str> {
        let fade = matches!(self.kind, TimerKind::Sleep | TimerKind::Sunrise);
        if self
            .time
            .as_deref()
            .is_some_and(|t| clock_time(t).is_none())
        {
            Some("time must be HH:MM")
        } else if self.in_minutes.is_some() && self.kind != TimerKind::Sleep {
            Some("in_minutes is only for sleep")
        } else if self.time.is_some() == self.in_minutes.is_some() {
            Some("give a time, or in_minutes for sleep")
        } else if self.in_minutes.is_some_and(|m| m > MAX_IN_MINUTES) {
            Some("in_minutes goes from 0 to 720")
        } else if self.in_minutes.is_some() && !self.days.is_empty() {
            Some("in_minutes runs only once")
        } else if fade != self.duration_minutes.is_some() {
            Some("duration_minutes is required by sleep and sunrise, and only by them")
        } else if self
            .duration_minutes
            .is_some_and(|m| !(1..=MAX_FADE_MINUTES).contains(&m))
        {
            Some("duration_minutes goes from 1 to 120")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub id: u64,
    pub spec: TimerSpec,
    /// Local "YYYY-MM-DDTHH:MM" at which it next starts to act; `None` while disabled.
    pub next: Option<String>,
    /// A fade of this timer is under way.
    pub running: bool,
}

/// Public view of a light. It never carries the Tuya device id, address or key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Light {
    pub id: String,
    pub name: String,
    /// Last state reported by the bulb; `None` until it reports one.
    pub power: Option<Power>,
    pub link: Link,
    #[serde(flatten)]
    pub attributes: Attributes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPower {
    pub power: Power,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetName {
    pub name: String,
}

pub const MAX_NAME_CHARS: usize = 32;

/// The name as it is stored, or `None` if it cannot be used.
pub fn light_name(name: &str) -> Option<&str> {
    let name = name.trim();
    let fits = (1..=MAX_NAME_CHARS).contains(&name.chars().count());
    (fits && !name.chars().any(char::is_control)).then_some(name)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    Unauthorized,
    LightNotFound,
    LightOffline,
    LightAuthFailed,
    /// The command was sent but the bulb did not report the new state in time.
    NotConfirmed,
    /// Not 1 to 32 characters once trimmed, or it has control characters.
    InvalidName,
    /// The light does not have what the change asks for.
    Unsupported,
    TimerNotFound,
    TooManyTimers,
    /// No sync session with this id: it ended or never existed.
    SyncNotFound,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: ErrorCode,
    /// Diagnostic text in English. Clients translate `code`, not this field.
    pub message: String,
}

/// Plain HTTP exposes the token, so it may only travel inside a private network.
pub fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            // 100.64.0.0/10 is what Tailscale assigns.
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || (a == 100 && b & 0xc0 == 64)
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// What the pairing QR code holds. It carries the token: show it, never log it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pairing {
    /// Format version.
    pub torolights: u8,
    pub address: String,
    pub token: String,
}

impl Pairing {
    pub const VERSION: u8 = 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn light_wire_format() {
        let light = Light {
            id: "desk".into(),
            name: "Escritorio".into(),
            power: None,
            link: Link::AuthFailed,
            attributes: Attributes::default(),
        };
        assert_eq!(
            serde_json::to_value(light).unwrap(),
            json!({"id": "desk", "name": "Escritorio", "power": null, "link": "auth_failed"})
        );
    }

    #[test]
    fn power_rejects_toggle() {
        assert!(serde_json::from_value::<SetPower>(json!({"power": "on"})).is_ok());
        assert!(serde_json::from_value::<SetPower>(json!({"power": "toggle"})).is_err());
    }

    #[test]
    fn light_names_are_trimmed_and_bounded() {
        assert_eq!(light_name("  Sofá  "), Some("Sofá"));
        assert_eq!(light_name(&"ñ".repeat(32)), Some("ñ".repeat(32).as_str()));
        for bad in ["", "   ", "a\nb", "a\u{7}", &"a".repeat(33)] {
            assert_eq!(light_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn light_attributes_are_flat_and_absent_when_unsupported() {
        let light = Light {
            id: "desk".into(),
            name: "Desk".into(),
            power: Some(Power::On),
            link: Link::Online,
            attributes: Attributes {
                brightness: Some(50),
                temperature: None,
                color: Some(Color {
                    hue: 120,
                    saturation: 80,
                }),
                mode: Some(Mode::Color),
            },
        };
        assert_eq!(
            serde_json::to_value(light).unwrap(),
            json!({"id": "desk", "name": "Desk", "power": "on", "link": "online",
                   "brightness": 50, "color": {"hue": 120, "saturation": 80}, "mode": "color"})
        );
    }

    #[test]
    fn a_state_change_is_partial_and_checked() {
        let problem = |value| {
            serde_json::from_value::<LightState>(value)
                .unwrap()
                .problem()
        };
        assert_eq!(problem(json!({"brightness": 1})), None);
        assert_eq!(problem(json!({"temperature": 100, "power": "on"})), None);
        for bad in [
            json!({}),
            json!({"brightness": 0}),
            json!({"brightness": 101}),
            json!({"temperature": 101}),
            json!({"color": {"hue": 360, "saturation": 0}}),
            json!({"color": {"hue": 0, "saturation": 101}}),
            json!({"color": {"hue": 0, "saturation": 0}, "temperature": 1}),
            json!({"mode": "color", "temperature": 1}),
            json!({"mode": "white", "color": {"hue": 0, "saturation": 0}}),
        ] {
            assert!(problem(bad.clone()).is_some(), "{bad}");
        }
        assert!(serde_json::from_value::<LightState>(json!({"dps": 1})).is_err());
    }

    #[test]
    fn a_timer_is_checked() {
        let problem = |value| {
            serde_json::from_value::<TimerSpec>(value)
                .unwrap()
                .problem()
        };
        for good in [
            json!({"kind": "on", "time": "07:30"}),
            json!({"kind": "off", "time": "23:59", "light": "desk", "days": ["sun", "mon"]}),
            json!({"kind": "sleep", "in_minutes": 0, "duration_minutes": 1}),
            json!({"kind": "sunrise", "time": "00:00", "duration_minutes": 120}),
        ] {
            assert_eq!(problem(good.clone()), None, "{good}");
        }
        for bad in [
            json!({"kind": "on"}),
            json!({"kind": "on", "time": "24:00"}),
            json!({"kind": "on", "time": "7:00"}),
            json!({"kind": "on", "time": "07:60"}),
            json!({"kind": "on", "time": "+7:00"}),
            json!({"kind": "on", "in_minutes": 5}),
            json!({"kind": "on", "time": "07:00", "duration_minutes": 5}),
            json!({"kind": "sleep", "time": "07:00"}),
            json!({"kind": "sleep", "time": "07:00", "in_minutes": 1, "duration_minutes": 5}),
            json!({"kind": "sleep", "in_minutes": 721, "duration_minutes": 5}),
            json!({"kind": "sleep", "in_minutes": 1, "duration_minutes": 5, "days": ["mon"]}),
            json!({"kind": "sunrise", "time": "07:00", "duration_minutes": 121}),
        ] {
            assert!(problem(bad.clone()).is_some(), "{bad}");
        }
    }

    #[test]
    fn error_wire_format() {
        let error = ApiError {
            code: ErrorCode::NotConfirmed,
            message: "x".into(),
        };
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            json!({"code": "not_confirmed", "message": "x"})
        );
    }
}
