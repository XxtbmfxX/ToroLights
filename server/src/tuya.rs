//! Real bulbs, through `rustuya`.
//!
//! In `rustuya` a successful send only means "queued", and Tuya frames carry no usable
//! request/response token. So a command is confirmed by any state report that arrives after it
//! was sent. What that cannot rule out is listed in `docs/servidor.md`.

use std::collections::BTreeMap;
use std::time::Duration;

use rustuya::tokio::{
    CommandType, Device, Discovery, DiscoveryBuilder, Event, LinkFailure, Listener, TuyaError,
    Version,
};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, watch};
use tokio::time::{Instant, MissedTickBehavior, interval, interval_at, timeout_at};
use torolights_common::{Attributes, Color, LightState, Link, Mode, Power};
use tracing::{info, warn};

use crate::api::LightEntry;
use crate::driver::{DriverError, LightDriver, SendFuture, SetStateFuture};
use crate::secrets::{DEFAULT_POWER_DP, LightSecret};

pub const TUYA_PORT: u16 = 6668;

// Data points of colour bulbs that switch on DP 20. A bulb has only those it reports.
const MODE_DP: u8 = 21;
/// White brightness, 10 to 1000.
const BRIGHTNESS_DP: u8 = 22;
/// 0 (warm) to 1000 (cold).
const TEMPERATURE_DP: u8 = 23;
/// `HHHHSSSSVVVV` in hex: hue 0 to 360, saturation and value 0 to 1000.
const COLOR_DP: u8 = 24;

/// From the arrival of a request to its answer.
const CONFIRM_DEADLINE: Duration = Duration::from_secs(1);
/// Bulbs push only changes, so a command that changes nothing is confirmed by asking.
const QUERY_INTERVAL: Duration = Duration::from_millis(250);
/// `rustuya` holds a command this long waiting for a connection. Being shorter than
/// `BACKOFF_MIN`, a link that drops just before the send cannot come back in time to run it.
const SEND_TIMEOUT: Duration = Duration::from_millis(100);
const BACKOFF_MIN: Duration = Duration::from_secs(1);
/// Low, so a bulb switched back on at the wall is usable within seconds.
const BACKOFF_MAX: Duration = Duration::from_secs(5);
/// How often to ask again after an unreadable reply, which may have been a one-off.
const RECHECK_INTERVAL: Duration = Duration::from_secs(2);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// A bulb cut at the wall closes nothing: only silence for `IDLE_TIMEOUT` reveals it.
const HEARTBEAT: Duration = Duration::from_secs(5);
const IDLE_TIMEOUT: Duration = Duration::from_secs(12);

/// Must run inside a tokio runtime.
pub fn connect_all(lights: &[LightSecret]) -> Vec<LightEntry> {
    if lights.is_empty() {
        return vec![];
    }
    // Fills in missing addresses and versions, and follows a bulb whose address changes.
    let discovery = DiscoveryBuilder::new().build();
    if let Err(error) = &discovery {
        warn!("discovery is unavailable: {error}");
    }
    connect_lights(lights, discovery.ok().as_ref())
}

/// A light that cannot be used is left out with a warning; the others must keep working.
pub fn connect_lights(lights: &[LightSecret], discovery: Option<&Discovery>) -> Vec<LightEntry> {
    let connect = |light: &LightSecret| match TuyaLight::connect(light, TUYA_PORT, discovery) {
        Ok(driver) => Some(LightEntry {
            id: light.id.clone(),
            name: light.name.clone(),
            driver: Box::new(driver),
        }),
        Err(error) => {
            warn!("skipped {error}");
            None
        }
    };
    lights.iter().filter_map(connect).collect()
}

/// Owns the only connection to one bulb.
pub struct TuyaLight {
    device: Device,
    power_dp: u8,
    state: watch::Receiver<State>,
    /// Held for a whole command. Fair, so commands run in arrival order and the last one wins.
    turn: Mutex<()>,
}

#[derive(Clone)]
struct State {
    connected: bool,
    link: Link,
    /// Reported data points, each with the number of the report that last carried it.
    dps: BTreeMap<u8, (Value, u64)>,
    /// Counters, so a waiting command can tell a new event from the cached state.
    reports: u64,
    rejections: u64,
    device22: bool,
}

impl TuyaLight {
    pub fn connect(
        light: &LightSecret,
        port: u16,
        discovery: Option<&Discovery>,
    ) -> Result<Self, String> {
        let failed = |e: &dyn std::fmt::Display| format!("light {:?}: {e}", light.id);
        let version = Version::parse(light.version.as_deref().unwrap_or_default())
            .ok_or_else(|| failed(&"unsupported protocol version"))?;
        let mut builder = Device::builder(light.tuya_id.expose(), light.key.expose())
            .port(port)
            .version(version)
            .backoff(BACKOFF_MIN, BACKOFF_MAX, Duration::from_millis(500))
            .connect_timeout(CONNECT_TIMEOUT)
            .handshake_timeout(Some(CONNECT_TIMEOUT))
            .send_timeout(SEND_TIMEOUT)
            .heartbeat(Some(HEARTBEAT))
            .idle_timeout(Some(IDLE_TIMEOUT));
        if let Some(ip) = light.ip {
            builder = builder.address(ip.to_string());
        }
        if let Some(discovery) = discovery {
            builder = builder.rediscover(discovery);
        }
        let device = builder.connect().map_err(|e| failed(&e))?;

        let (sender, state) = watch::channel(State {
            connected: false,
            link: Link::Offline,
            dps: BTreeMap::new(),
            reports: 0,
            rejections: 0,
            device22: false,
        });
        let frames = device.listener();
        let (id, dp) = (light.id.clone(), light.power_dp);
        tokio::spawn(track(id, device.clone(), frames, dp, sender));
        Ok(Self {
            device,
            power_dp: dp,
            state,
            turn: Mutex::new(()),
        })
    }

    async fn command(&self, change: LightState) -> Result<(), DriverError> {
        // Counted from arrival. Each waiter's deadline is later than that of those ahead of it,
        // so a queued command always gets its turn to be sent.
        let deadline = Instant::now() + CONFIRM_DEADLINE;
        let _turn = self.turn.lock().await;

        let mut state = self.state.clone();
        let before = state.borrow_and_update().clone();
        if !before.connected {
            return Err(unless_rejected(&before, DriverError::Offline));
        }
        // Until the first report nothing is known about what the bulb supports.
        let only_power = LightState {
            power: change.power,
            ..LightState::default()
        };
        if change != only_power && before.reports == 0 {
            return Err(unless_rejected(&before, DriverError::NotConfirmed));
        }
        let wanted = plan(&before.dps, self.power_dp, change)?;
        let dps: Map<_, _> = wanted
            .iter()
            .map(|(dp, value)| (dp.to_string(), value.clone()))
            .collect();
        // Sent even if the cached state already matches: it may be out of date.
        self.device
            .set_dps(Value::Object(dps))
            .await
            .map_err(|error| match error {
                TuyaError::Core(_) => DriverError::AuthFailed,
                _ => DriverError::Offline,
            })?;

        let confirmed = async {
            let mut query = interval_at(Instant::now() + QUERY_INTERVAL, QUERY_INTERVAL);
            loop {
                let now = state.borrow_and_update().clone();
                let reported = |(dp, value): (&u8, &Value)| {
                    now.dps
                        .get(dp)
                        .is_some_and(|(seen, at)| *at > before.reports && same(seen, value))
                };
                if wanted.iter().all(reported) {
                    return Ok(());
                }
                if now.rejections > before.rejections {
                    return Err(DriverError::AuthFailed);
                }
                if !now.connected {
                    return Err(unless_rejected(&now, DriverError::NotConfirmed));
                }
                tokio::select! {
                    changed = state.changed() => {
                        changed.map_err(|_| DriverError::NotConfirmed)?;
                    }
                    _ = query.tick() => request_state(&self.device, self.power_dp, now.device22).await,
                }
            }
        };
        timeout_at(deadline, confirmed).await.unwrap_or_else(|_| {
            Err(unless_rejected(
                &self.state.borrow(),
                DriverError::NotConfirmed,
            ))
        })
    }
}

impl LightDriver for TuyaLight {
    fn state(&self) -> (Option<Power>, Link) {
        let state = self.state.borrow();
        (power(&state.dps, self.power_dp), state.link)
    }

    fn attributes(&self) -> Attributes {
        attributes(&self.state.borrow().dps, self.power_dp)
    }

    fn set_state(&self, change: LightState) -> SetStateFuture<'_> {
        Box::pin(self.command(change))
    }

    fn send_frame(&self, change: LightState) -> SendFuture<'_> {
        Box::pin(async move {
            let Ok(_turn) = self.turn.try_lock() else {
                return false;
            };
            let wanted = {
                let state = self.state.borrow();
                if !state.connected || state.reports == 0 {
                    return false;
                }
                plan(&state.dps, self.power_dp, change)
            };
            let Ok(wanted) = wanted else {
                return false;
            };
            let dps: Map<_, _> = wanted
                .into_iter()
                .map(|(dp, value)| (dp.to_string(), value))
                .collect();
            // Errors are not reported: the next frame replaces this one.
            self.device.set_dps(Value::Object(dps)).await.is_ok()
        })
    }
}

fn power(dps: &BTreeMap<u8, (Value, u64)>, power_dp: u8) -> Option<Power> {
    let on = dps.get(&power_dp)?.0.as_bool()?;
    Some(if on { Power::On } else { Power::Off })
}

/// Hue, saturation and value as the bulb writes them.
type Hsv = (u16, u16, u16);

/// An empty string is a colour never set. Any other shape is a layout we must not write.
fn parse_hsv(text: &str) -> Option<Hsv> {
    if text.is_empty() {
        return Some((0, 1000, 1000));
    }
    if text.len() != 12 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |at: usize| u16::from_str_radix(&text[at..at + 4], 16).ok();
    Some((part(0)?.min(360), part(4)?.min(1000), part(8)?.min(1000)))
}

/// What the reported data points say the light can do.
struct Seen {
    mode: Option<Mode>,
    has_mode: bool,
    white: Option<u8>,
    temperature: Option<u8>,
    hsv: Option<Hsv>,
}

/// From the bulb's 0 to 1000.
fn percent(raw: u64) -> u8 {
    ((raw.min(1000) + 5) / 10) as u8
}

impl Seen {
    fn new(dps: &BTreeMap<u8, (Value, u64)>, power_dp: u8) -> Self {
        // Bulbs with the old layout number everything differently: power only.
        let value = |dp| {
            dps.get(&dp)
                .filter(|_| power_dp == DEFAULT_POWER_DP)
                .map(|(value, _)| value)
        };
        let mode = value(MODE_DP).and_then(Value::as_str);
        let number = |dp| value(dp).and_then(Value::as_u64);
        let color = value(COLOR_DP).and_then(Value::as_str).and_then(parse_hsv);
        Self {
            has_mode: mode.is_some(),
            mode: match mode {
                Some("white") => Some(Mode::White),
                Some("colour") => Some(Mode::Color),
                _ => None,
            },
            white: number(BRIGHTNESS_DP).map(|raw| percent(raw).max(1)),
            temperature: number(TEMPERATURE_DP).map(percent),
            // Without the mode data point the colour cannot be shown.
            hsv: color.filter(|_| mode.is_some()),
        }
    }

    /// The one in use: in colour mode it is the colour's value.
    fn brightness(&self) -> Option<u8> {
        let value = self.hsv.map(|(_, _, v)| percent(v.into()).max(1));
        match self.mode {
            Some(Mode::Color) => value.or(self.white),
            _ => self.white.or(value),
        }
    }
}

fn attributes(dps: &BTreeMap<u8, (Value, u64)>, power_dp: u8) -> Attributes {
    let seen = Seen::new(dps, power_dp);
    Attributes {
        brightness: seen.brightness(),
        temperature: seen.temperature,
        color: seen.hsv.map(|(hue, saturation, _)| Color {
            hue: hue % 360,
            saturation: percent(saturation.into()),
        }),
        mode: seen.mode,
    }
}

/// The data points to write for `change`.
fn plan(
    dps: &BTreeMap<u8, (Value, u64)>,
    power_dp: u8,
    change: LightState,
) -> Result<BTreeMap<u8, Value>, DriverError> {
    let seen = Seen::new(dps, power_dp);
    let has_white = seen.white.is_some() || seen.temperature.is_some();
    let lacks = change.brightness.is_some() && seen.brightness().is_none()
        || change.temperature.is_some() && seen.temperature.is_none()
        || (change.color.is_some() || change.mode == Some(Mode::Color)) && seen.hsv.is_none()
        || change.mode == Some(Mode::White) && !has_white;
    if lacks {
        return Err(DriverError::Unsupported);
    }

    let mut wanted = BTreeMap::new();
    if let Some(power) = change.power {
        wanted.insert(power_dp, json!(power == Power::On));
    }
    let white = change.temperature.is_some() || change.mode == Some(Mode::White);
    let colored = change.color.is_some()
        || change.mode == Some(Mode::Color)
        // Brightness alone applies to what the light is showing.
        || !white
            && change.brightness.is_some()
            && (seen.mode == Some(Mode::Color) || seen.white.is_none());
    match seen.hsv {
        Some((hue, saturation, _)) if colored => {
            let (hue, saturation) = change.color.map_or((hue, saturation), |color| {
                (color.hue, u16::from(color.saturation) * 10)
            });
            let brightness = change.brightness.or_else(|| seen.brightness());
            let value = brightness.map_or(1000, |b| u16::from(b) * 10);
            wanted.insert(MODE_DP, json!("colour"));
            let hsv = format!("{hue:04x}{saturation:04x}{value:04x}");
            wanted.insert(COLOR_DP, json!(hsv));
        }
        _ if white || change.brightness.is_some() => {
            if seen.has_mode {
                wanted.insert(MODE_DP, json!("white"));
            }
            if let Some(brightness) = change.brightness {
                wanted.insert(BRIGHTNESS_DP, json!(u16::from(brightness) * 10));
            }
            if let Some(temperature) = change.temperature {
                wanted.insert(TEMPERATURE_DP, json!(u16::from(temperature) * 10));
            }
        }
        _ => {}
    }
    Ok(wanted)
}

/// Bulbs may answer hex in capitals.
fn same(seen: &Value, wanted: &Value) -> bool {
    match (seen.as_str(), wanted.as_str()) {
        (Some(seen), Some(wanted)) => seen.eq_ignore_ascii_case(wanted),
        _ => seen == wanted,
    }
}

fn unless_rejected(state: &State, error: DriverError) -> DriverError {
    if state.link == Link::AuthFailed {
        DriverError::AuthFailed
    } else {
        error
    }
}

/// Keeps `State` up to date for as long as the connection task lives.
async fn track(
    id: String,
    device: Device,
    mut frames: Listener,
    dp: u8,
    sender: watch::Sender<State>,
) {
    let mut connected = device.watch_connected();
    let mut failure = device.watch_failure();
    let mut auth_error = device.watch_error();
    // v3.1 to v3.3 have no handshake and `rustuya` hands over what it cannot decrypt as if it
    // were valid, so a wrong key is recognised here, by the unreadable replies.
    let mut unreadable = false;
    let mut recheck = interval(RECHECK_INTERVAL);
    recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut state = sender.borrow().clone();

    loop {
        let mut ask = false;
        let (alive, event) = tokio::select! {
            _ = recheck.tick(), if unreadable && state.connected => {
                ask = true;
                (true, None)
            }
            event = frames.recv() => (event.is_some(), event),
            changed = connected.changed() => (changed.is_ok(), None),
            changed = failure.changed() => (changed.is_ok(), None),
            changed = auth_error.changed() => (changed.is_ok(), None),
        };
        if !alive {
            return;
        }

        let was_connected = state.connected;
        state.connected = *connected.borrow_and_update();
        if state.connected && !was_connected {
            // It may have been power-cycled; what we knew no longer counts.
            state.dps.clear();
            ask = true;
        }
        match event {
            Some(Event::Frame(message)) => match read(&message.payload) {
                Reply::Dps(reported) => {
                    unreadable = false;
                    state.reports += 1;
                    for (number, value) in reported {
                        if let Ok(number) = number.parse::<u8>() {
                            state.dps.insert(number, (value, state.reports));
                        }
                    }
                }
                Reply::NeedsDevice22 => {
                    unreadable = false;
                    ask |= !state.device22;
                    state.device22 = true;
                }
                Reply::Unreadable => {
                    unreadable = true;
                    state.rejections += 1;
                }
                Reply::Empty => {}
            },
            Some(Event::Lagged(_)) => ask = true,
            None => {}
        }

        let rejected = unreadable || auth_error.borrow_and_update().is_some();
        let link = link(state.connected, rejected, *failure.borrow_and_update());
        if link != state.link {
            info!(light = id, ?link, "link changed");
            state.link = link;
        }
        sender.send_replace(state.clone());
        if ask {
            request_state(&device, dp, state.device22).await;
        }
    }
}

fn link(connected: bool, rejected: bool, failure: Option<LinkFailure>) -> Link {
    use LinkFailure::{Dial, DialTimeout, HandshakeTimeout, NotLocated};
    match failure {
        _ if connected && !rejected => Link::Online,
        // An earlier rejection says nothing about a bulb we can no longer reach.
        Some(Dial(_) | DialTimeout | NotLocated) if !connected => Link::Offline,
        // Reachable, but it will not negotiate a session with our key and version.
        Some(HandshakeTimeout) => Link::AuthFailed,
        _ if rejected => Link::AuthFailed,
        _ => Link::Offline,
    }
}

/// Errors are ignored: an unanswered query simply confirms nothing.
async fn request_state(device: &Device, dp: u8, device22: bool) {
    let _ = if device22 {
        // This firmware only answers for the data points it is asked about.
        let mut dps = Map::from_iter([(dp.to_string(), Value::Null)]);
        if dp == DEFAULT_POWER_DP {
            for extra in MODE_DP..=COLOR_DP {
                dps.insert(extra.to_string(), Value::Null);
            }
        }
        device
            .send(CommandType::ControlNew, Some(Value::Object(dps)))
            .await
    } else {
        device.query().await
    };
}

enum Reply {
    /// Data points, by number.
    Dps(Map<String, Value>),
    /// "device22" firmware refuses the ordinary query; TinyTuya detects it by the same text.
    NeedsDevice22,
    Unreadable,
    /// Bare acknowledgement; proves nothing about the key.
    Empty,
}

fn read(payload: &[u8]) -> Reply {
    if payload.is_empty() {
        return Reply::Empty;
    }
    match serde_json::from_slice::<Value>(payload) {
        Ok(json) => {
            // v3.4 and v3.5 nest it under `data`.
            let dps = json.get("dps").unwrap_or(&json["data"]["dps"]);
            Reply::Dps(dps.as_object().cloned().unwrap_or_default())
        }
        Err(_) if payload.windows(12).any(|text| text == b"data unvalid") => Reply::NeedsDevice22,
        Err(_) => Reply::Unreadable,
    }
}
