//! Music sync sessions: colour frames sent without confirmation, and the state each light goes
//! back to afterwards.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::task::JoinSet;
use tokio::time::{Instant, sleep};
use torolights_common::music::{ColorFrame, SyncSession, first_frame, limit};
use torolights_common::{Color, LightState, Link, Mode, Power};
use tracing::{info, warn};

use crate::api::LightEntry;

/// A session without frames for this long ends: the app was probably killed.
pub const EXPIRY: Duration = Duration::from_secs(3);
/// At most 10 frames per second reach a light.
pub const MIN_INTERVAL: Duration = Duration::from_millis(100);
/// No frames for a light this long after it is restored, so that restarting sessions in a loop
/// cannot make it flash.
pub const COOLDOWN: Duration = Duration::from_secs(1);

pub struct MusicSync {
    lights: Arc<Vec<LightEntry>>,
    /// One per light, held while something of a session is being sent to it.
    gates: Vec<Arc<tokio::sync::Mutex<()>>>,
    session: Mutex<Option<Session>>,
    /// One per light, kept across sessions: the flash limit does not restart with them.
    shown: Vec<Mutex<Shown>>,
}

#[derive(Default)]
struct Shown {
    /// The last frame that went out.
    frame: Option<ColorFrame>,
    tried: Option<Instant>,
    resume: Option<Instant>,
    /// Frames went out since the light was last restored.
    changed: bool,
}

/// While held, sync sends nothing to the light.
pub type Hold = tokio::sync::OwnedMutexGuard<()>;

struct Session {
    id: u64,
    members: BTreeMap<usize, Member>,
    seq: Option<u64>,
    heard: Instant,
}

struct Member {
    restore: LightState,
}

/// What the light shows now, as a change that brings it back.
fn snapshot(light: &LightEntry) -> Option<LightState> {
    let (power, link) = light.driver.state();
    let now = light.driver.attributes();
    if link != Link::Online || now.color.is_none() {
        return None;
    }
    let colored = now.mode == Some(Mode::Color);
    Some(LightState {
        power,
        brightness: now.brightness,
        temperature: now.temperature.filter(|_| !colored),
        color: now.color.filter(|_| colored),
        mode: now.mode,
    })
}

impl MusicSync {
    pub fn new(lights: Arc<Vec<LightEntry>>) -> Arc<Self> {
        Arc::new(Self {
            gates: lights.iter().map(|_| Default::default()).collect(),
            shown: lights.iter().map(|_| Default::default()).collect(),
            lights,
            session: Mutex::new(None),
        })
    }

    fn session(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn shown(&self, light: usize) -> MutexGuard<'_, Shown> {
        self.shown[light].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replaces any session. `busy` lights are left alone. `None` if no light can follow one.
    pub async fn start(self: &Arc<Self>, busy: impl Fn(usize) -> bool) -> Option<SyncSession> {
        let previous = self.session().as_ref().map(|session| session.id);
        if let Some(id) = previous {
            self.stop(id).await;
        }
        // Holding every gate, so no manual command or restore is halfway.
        let mut held = Vec::new();
        for gate in &self.gates {
            held.push(gate.lock().await);
        }
        let members: BTreeMap<usize, Member> = self
            .lights
            .iter()
            .enumerate()
            .filter_map(|(index, light)| {
                let restore = snapshot(light).filter(|_| !busy(index))?;
                Some((index, Member { restore }))
            })
            .collect();
        if members.is_empty() {
            return None;
        }
        let lights = members
            .keys()
            .map(|index| self.lights[*index].id.clone())
            .collect();
        // Unpredictable, so frames of a session from before a restart match nothing.
        let id = u64::from(getrandom::u32().unwrap_or_default());
        *self.session() = Some(Session {
            id,
            members,
            seq: None,
            heard: Instant::now(),
        });
        info!("music sync started");
        tokio::spawn(self.clone().expire(id));
        Some(SyncSession {
            session: id,
            lights,
        })
    }

    async fn expire(self: Arc<Self>, id: u64) {
        loop {
            sleep(Duration::from_millis(500)).await;
            let heard = match self.session().as_ref() {
                Some(session) if session.id == id => session.heard,
                _ => return,
            };
            if heard.elapsed() >= EXPIRY {
                info!("music sync expired");
                self.stop(id).await;
                return;
            }
        }
    }

    /// Sends one frame without waiting. A frame that is late, too soon or finds its light busy
    /// is dropped, never queued. False, and nothing changes, if there is no such session.
    pub fn frame(self: &Arc<Self>, id: u64, seq: u64, color: ColorFrame) -> bool {
        let mut guard = self.session();
        let Some(session) = guard.as_mut().filter(|session| session.id == id) else {
            return false;
        };
        if session.seq.is_some_and(|last| seq <= last) {
            return true;
        }
        session.seq = Some(seq);
        let now = Instant::now();
        session.heard = now;
        for &index in session.members.keys() {
            let Ok(gate) = self.gates[index].clone().try_lock_owned() else {
                continue;
            };
            // Limited here too, whatever the client sends.
            let next = {
                let mut shown = self.shown(index);
                let soon = shown
                    .tried
                    .is_some_and(|at| now.duration_since(at) < MIN_INTERVAL);
                if soon || shown.resume.is_some_and(|at| now < at) {
                    continue;
                }
                shown.tried = Some(now);
                shown
                    .frame
                    .map_or_else(|| first_frame(color), |last| limit(last, color))
            };
            let sync = self.clone();
            tokio::spawn(async move {
                let change = LightState {
                    power: Some(Power::On),
                    brightness: Some(next.brightness),
                    temperature: None,
                    color: Some(Color {
                        hue: next.hue,
                        saturation: next.saturation,
                    }),
                    mode: Some(Mode::Color),
                };
                // The limit only moves with what was really sent.
                if sync.lights[index].driver.send_frame(change).await {
                    let mut shown = sync.shown(index);
                    shown.frame = Some(next);
                    shown.changed = true;
                }
                drop(gate);
            });
        }
        true
    }

    /// Takes a light out of the session, leaving it as it is: someone else commands it now. Hold
    /// the result while commanding it.
    pub async fn release(&self, light: usize) -> Hold {
        let hold = self.gates[light].clone().lock_owned().await;
        let mut guard = self.session();
        if let Some(session) = guard.as_mut() {
            session.members.remove(&light);
            if session.members.is_empty() {
                *guard = None;
            }
        }
        hold
    }

    /// Ends the session and puts its lights back, even if the caller stops waiting. False if
    /// there is no such session.
    pub async fn stop(self: &Arc<Self>, id: u64) -> bool {
        tokio::spawn(self.clone().restore(id))
            .await
            .unwrap_or_default()
    }

    async fn restore(self: Arc<Self>, id: u64) -> bool {
        let indexes: Vec<usize> = match self.session().as_ref() {
            Some(session) if session.id == id => session.members.keys().copied().collect(),
            _ => return false,
        };
        let mut restoring = JoinSet::new();
        for index in indexes {
            let gate = self.gates[index].clone().lock_owned().await;
            // A manual command may have taken the light while we waited.
            let member = self
                .session()
                .as_mut()
                .filter(|session| session.id == id)
                .and_then(|session| session.members.remove(&index));
            let Some(member) = member else {
                continue;
            };
            let sync = self.clone();
            restoring.spawn(async move {
                let light = &sync.lights[index];
                if let Err(error) = light.driver.set_state(member.restore).await {
                    warn!(
                        "light {:?}: could not restore after music sync: {}",
                        light.id,
                        error.message()
                    );
                }
                let mut shown = sync.shown(index);
                if std::mem::take(&mut shown.changed) {
                    shown.resume = Some(Instant::now() + COOLDOWN);
                }
                drop(shown);
                drop(gate);
            });
        }
        self.session().take_if(|session| session.id == id);
        restoring.join_all().await;
        true
    }
}
