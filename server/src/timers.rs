//! Timers, run by the server: S6 to S8 of the daily use specification.
//!
//! A due timer becomes a job: the lights still to be driven between a start and an end. Jobs are
//! saved with the timers, so a fade goes on after a restart while its window is open. A manual
//! command removes its light from every job.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use jiff::civil::{Date, Weekday as Day};
use jiff::{ToSpan, Zoned};
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;
use tokio::time::MissedTickBehavior;
use torolights_common::{
    LightState, Link, MAX_TIMERS, Mode, Power, Timer, TimerKind, TimerSpec, Weekday, clock_time,
};
use tracing::{info, warn};

use crate::api::LightEntry;
use crate::secrets::Store;
use crate::sync::MusicSync;

/// The server's local time, replaced in tests.
pub type Clock = Arc<dyn Fn() -> Zoned + Send + Sync>;

/// An occurrence older than this is skipped: the computer was off or suspended.
const LATE: i64 = 5 * 60;
/// How long after its end a job keeps retrying.
const RETRY: i64 = 2 * 60;
/// Between two commands of a job to the same light.
const STEP: i64 = 5;
const TICK: Duration = Duration::from_secs(1);
const VERSION: u8 = 1;

pub fn system_clock() -> Clock {
    Arc::new(Zoned::now)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Saved {
    id: u64,
    spec: TimerSpec,
    /// Occurrences that started before the timer was set do not count.
    armed: i64,
    /// The only start of a timer without days.
    at: Option<i64>,
    /// Day of the last occurrence handled, so that a repeated hour or a clock set back does not
    /// run it again.
    last: Option<Date>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Job {
    seq: u64,
    timer: u64,
    kind: TimerKind,
    /// Unix seconds.
    start: i64,
    end: i64,
    until: i64,
    lights: BTreeMap<String, Progress>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Progress {
    /// Brightness a sleep fade started from.
    from: Option<u8>,
    /// A sunrise has switched the light on.
    started: bool,
    /// Brightness last confirmed.
    #[serde(skip)]
    sent: Option<u8>,
    #[serde(skip)]
    not_before: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Data {
    version: u8,
    /// The last id and job number given.
    last_id: u64,
    timers: Vec<Saved>,
    jobs: Vec<Job>,
}

impl Data {
    fn parse(text: &str) -> Result<Self, String> {
        let data: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let valid = data.version == VERSION
            && data.timers.len() <= MAX_TIMERS
            && data.timers.iter().all(|t| t.spec.problem().is_none());
        valid
            .then_some(data)
            .ok_or_else(|| "unknown version or invalid timer".into())
    }

    fn drives(&self, light: &str) -> bool {
        self.jobs.iter().any(|job| job.lights.contains_key(light))
    }

    fn drop_light(&mut self, light: &str) -> bool {
        let mut dropped = false;
        for job in &mut self.jobs {
            dropped |= job.lights.remove(light).is_some();
        }
        self.jobs.retain(|job| !job.lights.is_empty());
        dropped
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }
}

#[derive(Debug)]
pub enum TimerError {
    NotFound,
    UnknownLight,
    TooMany,
    /// It could not be saved, so nothing changed.
    Storage(String),
}

/// One command to one light.
struct Step {
    job: u64,
    light: usize,
    change: LightState,
    /// Nothing is left to do for this light once it is confirmed.
    last: bool,
}

pub struct Timers {
    lights: Arc<Vec<LightEntry>>,
    /// A timer step takes its light away from music sync.
    sync: Arc<MusicSync>,
    /// One per light, held while commanding it. A manual command removes the light from the jobs
    /// before taking it, and a step looks for its job after taking it: a late step can therefore
    /// never follow a newer manual command.
    gates: Vec<tokio::sync::Mutex<()>>,
    data: Mutex<Data>,
    /// Absent when nothing outlives the server.
    store: Option<Store>,
    /// The saved file could not be read, so it must not be written over.
    unreadable: bool,
    clock: Clock,
}

impl Timers {
    pub fn new(
        lights: Arc<Vec<LightEntry>>,
        sync: Arc<MusicSync>,
        store: Option<Store>,
        clock: Clock,
    ) -> Arc<Self> {
        let mut unreadable = false;
        let loaded = store.as_ref().map(|store| store.load_timers(Data::parse));
        let data = match loaded {
            Some(Ok(data)) => data,
            Some(Err(error)) => {
                // Saving would destroy a file that could not even be read.
                warn!("{error}; timer changes are refused until the server restarts");
                unreadable = true;
                None
            }
            None => None,
        };
        Arc::new(Self {
            gates: lights.iter().map(|_| Default::default()).collect(),
            lights,
            sync,
            data: Mutex::new(data.unwrap_or(Data {
                version: VERSION,
                ..Data::default()
            })),
            store,
            unreadable,
            clock,
        })
    }

    /// Acts on the timers until the server stops.
    pub async fn run(self: Arc<Self>) {
        let mut every = tokio::time::interval(TICK);
        every.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            self.tick().await;
        }
    }

    /// Starts what is due and sends the commands of this moment.
    pub async fn tick(self: &Arc<Self>) {
        let mut sending = JoinSet::new();
        let (taken, steps) = self.blocking(Self::plan).await;
        // A timer takes its lights from music sync at once, not at its first command.
        for light in taken {
            drop(self.sync.release(light).await);
        }
        for step in steps {
            sending.spawn(self.clone().send(step));
        }
        sending.join_all().await;
    }

    /// A timer is acting on this light.
    pub fn drives(&self, light: usize) -> bool {
        self.data().drives(&self.lights[light].id)
    }

    /// Cancels what the timers are doing with a light, because someone gave it an order. Hold the
    /// result while carrying out that order.
    pub async fn manual(self: &Arc<Self>, light: usize) -> tokio::sync::MutexGuard<'_, ()> {
        let id = self.lights[light].id.clone();
        self.blocking(move |timers| {
            let mut data = timers.data();
            if data.drop_light(&id) {
                timers.keep(&data);
            }
        })
        .await;
        self.gates[light].lock().await
    }

    pub fn list(&self) -> Vec<Timer> {
        let data = self.data();
        let now = (self.clock)();
        data.timers
            .iter()
            .map(|timer| view(&data, timer, &now))
            .collect()
    }

    /// Adds a timer, or replaces the one with `id`.
    pub async fn put(
        self: &Arc<Self>,
        id: Option<u64>,
        spec: TimerSpec,
    ) -> Result<Timer, TimerError> {
        let known = |light: &String| self.lights.iter().any(|entry| &entry.id == light);
        if !spec.light.iter().all(known) {
            return Err(TimerError::UnknownLight);
        }
        self.change(move |data, now| {
            let position = match id {
                Some(id) => Some(
                    data.timers
                        .iter()
                        .position(|t| t.id == id)
                        .ok_or(TimerError::NotFound)?,
                ),
                None if data.timers.len() >= MAX_TIMERS => return Err(TimerError::TooMany),
                None => None,
            };
            let id = id.unwrap_or_else(|| data.next_id());
            let timer = Saved {
                id,
                armed: now.timestamp().as_second(),
                at: once_at(&spec, now),
                last: None,
                spec,
            };
            data.jobs.retain(|job| job.timer != id);
            let shown = view(data, &timer, now);
            match position {
                Some(position) => data.timers[position] = timer,
                None => data.timers.push(timer),
            }
            Ok(shown)
        })
        .await
    }

    pub async fn delete(self: &Arc<Self>, id: u64) -> Result<Vec<Timer>, TimerError> {
        self.change(move |data, _| {
            let before = data.timers.len();
            data.timers.retain(|timer| timer.id != id);
            data.jobs.retain(|job| job.timer != id);
            (data.timers.len() < before)
                .then_some(())
                .ok_or(TimerError::NotFound)
        })
        .await?;
        Ok(self.list())
    }

    /// Changes a copy, and keeps it only once it is saved.
    async fn change<T: Send + 'static>(
        self: &Arc<Self>,
        change: impl FnOnce(&mut Data, &Zoned) -> Result<T, TimerError> + Send + 'static,
    ) -> Result<T, TimerError> {
        self.blocking(move |timers| {
            let mut data = timers.data();
            let mut changed = data.clone();
            let result = change(&mut changed, &(timers.clock)())?;
            timers.save(&changed).map_err(TimerError::Storage)?;
            *data = changed;
            Ok(result)
        })
        .await
    }

    /// Off the async threads: saving waits for the disk and for other processes.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> T + Send + 'static,
    ) -> T {
        let timers = self.clone();
        tokio::task::spawn_blocking(move || work(&timers))
            .await
            .expect("a timer task does not panic")
    }

    fn data(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap()
    }

    fn save(&self, data: &Data) -> Result<(), String> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        if self.unreadable {
            return Err("the timers file could not be read when the server started".into());
        }
        let text = serde_json::to_string(data).map_err(|_| "cannot encode the timers")?;
        store.save_timers(&text)
    }

    /// For changes that happen whether or not they can be saved.
    fn keep(&self, data: &Data) {
        if let Err(error) = self.save(data) {
            warn!("cannot save: {error}");
        }
    }

    /// The commands of this moment, and every light a timer is on, even with nothing to send.
    fn plan(&self) -> (Vec<usize>, Vec<Step>) {
        let mut data = self.data();
        let now = (self.clock)();
        let mut changed = self.start_due(&mut data, &now);
        let now = now.timestamp().as_second();
        let taken: Vec<usize> = (0..self.lights.len())
            .filter(|&light| data.drives(&self.lights[light].id))
            .collect();
        let mut steps = Vec::new();
        for job in &mut data.jobs {
            let (kind, seq) = (job.kind, job.seq);
            let (start, end, until) = (job.start, job.end, job.until);
            job.lights.retain(|id, progress| {
                let Some(light) = self.lights.iter().position(|l| &l.id == id) else {
                    changed = true;
                    return false;
                };
                if now >= until {
                    warn!("light {id:?}: a timer gave up");
                    changed = true;
                    return false;
                }
                if now < progress.not_before {
                    return true;
                }
                let before = (progress.from, progress.started);
                let next = step(kind, start, end, now, &self.lights[light], progress);
                changed |= before != (progress.from, progress.started);
                match next {
                    Next::Wait => true,
                    Next::Done => {
                        changed = true;
                        false
                    }
                    Next::Send(change, last) => {
                        // Never wait past the end for the last command.
                        let later = now + STEP;
                        progress.not_before = if now < end { later.min(end) } else { later };
                        steps.push(Step {
                            job: seq,
                            light,
                            change,
                            last,
                        });
                        true
                    }
                }
            });
        }
        data.jobs.retain(|job| !job.lights.is_empty());
        if changed {
            self.keep(&data);
        }
        (taken, steps)
    }

    /// Turns the occurrences that are due into jobs.
    fn start_due(&self, data: &mut Data, now: &Zoned) -> bool {
        let mut changed = false;
        let second = now.timestamp().as_second();
        for index in 0..data.timers.len() {
            let timer = &data.timers[index];
            let Some((day, start)) = due(timer, now) else {
                continue;
            };
            changed = true;
            let (id, spec) = (timer.id, timer.spec.clone());
            let timer = &mut data.timers[index];
            timer.last = day;
            if day.is_none() {
                timer.spec.enabled = false;
            }
            if second - start > LATE {
                info!(timer = id, "skipped: more than 5 minutes late");
                continue;
            }
            let lights: BTreeMap<String, Progress> = self
                .lights
                .iter()
                .filter(|light| spec.light.as_ref().is_none_or(|id| id == &light.id))
                .map(|light| (light.id.clone(), Progress::default()))
                .collect();
            for light in lights.keys() {
                data.drop_light(light);
            }
            let end = start + fade_seconds(&spec);
            let seq = data.next_id();
            info!(timer = id, "started");
            data.jobs.push(Job {
                seq,
                timer: id,
                kind: spec.kind,
                start,
                end,
                until: end.max(second) + RETRY,
                lights,
            });
        }
        changed
    }

    async fn send(self: Arc<Self>, step: Step) {
        let entry = &self.lights[step.light];
        let _gate = self.gates[step.light].lock().await;
        let wanted = |data: &Data| {
            data.jobs
                .iter()
                .any(|job| job.seq == step.job && job.lights.contains_key(&entry.id))
        };
        if !wanted(&self.data()) {
            return;
        }
        let _music = self.sync.release(step.light).await;
        if let Err(error) = entry.driver.set_state(step.change).await {
            warn!(
                "light {:?}: a timer step failed: {}",
                entry.id,
                error.message()
            );
            return;
        }
        self.blocking(move |timers| {
            let mut data = timers.data();
            let id = &timers.lights[step.light].id;
            let Some(job) = data.jobs.iter_mut().find(|job| job.seq == step.job) else {
                return;
            };
            let Some(progress) = job.lights.get_mut(id) else {
                return;
            };
            progress.sent = step.change.brightness;
            let first = step.change.power == Some(Power::On) && !progress.started;
            progress.started |= first;
            if step.last {
                job.lights.remove(id);
                data.jobs.retain(|job| !job.lights.is_empty());
            }
            if first || step.last {
                timers.keep(&data);
            }
        })
        .await;
    }
}

enum Next {
    Wait,
    /// Nothing is left to do for this light.
    Done,
    /// The command, and whether it is the last one.
    Send(LightState, bool),
}

fn step(
    kind: TimerKind,
    start: i64,
    end: i64,
    now: i64,
    light: &LightEntry,
    progress: &mut Progress,
) -> Next {
    let power = |power| LightState {
        power: Some(power),
        ..LightState::default()
    };
    let level = |brightness| LightState {
        brightness: Some(brightness),
        ..LightState::default()
    };
    let (seen, link) = light.driver.state();
    let online = link == Link::Online;
    let switched_off = online && seen == Some(Power::Off);
    let has = light.driver.attributes();
    let elapsed = ((now - start) as f64 / (end - start).max(1) as f64).clamp(0.0, 1.0);
    let finished = now >= end;
    match kind {
        TimerKind::On => Next::Send(power(Power::On), true),
        TimerKind::Off => Next::Send(power(Power::Off), true),
        // A sleep fade only ever takes light away: one that is off stays off.
        TimerKind::Sleep if switched_off => Next::Done,
        TimerKind::Sleep if finished => Next::Send(power(Power::Off), true),
        TimerKind::Sleep => {
            if progress.from.is_none() && online {
                progress.from = has.brightness;
            }
            let Some(from) = progress.from else {
                return Next::Wait;
            };
            let target = (f64::from(from) - f64::from(from.saturating_sub(1)) * elapsed).round();
            let target = target as u8;
            if progress.sent == Some(target) {
                Next::Wait
            } else {
                Next::Send(level(target), false)
            }
        }
        TimerKind::Sunrise => {
            // Switched off by other means after it began: leave it alone.
            if progress.started && switched_off && !finished {
                return Next::Done;
            }
            let dimmable = has.brightness.is_some();
            if !finished && !dimmable {
                return Next::Wait;
            }
            let target = (1.0 + 99.0 * elapsed).round() as u8;
            let mut change = LightState {
                brightness: dimmable.then_some(target),
                ..LightState::default()
            };
            if !progress.started {
                change.power = Some(Power::On);
                if !finished {
                    change.temperature = has.temperature.map(|_| 0);
                    // Bulbs without a temperature still have to leave colour mode.
                    if change.temperature.is_none() && has.color.is_some() {
                        change.mode = Some(Mode::White);
                    }
                }
            } else if !dimmable {
                return Next::Done;
            }
            if !finished && progress.started && progress.sent == Some(target) {
                Next::Wait
            } else {
                Next::Send(change, finished)
            }
        }
    }
}

fn fade_seconds(spec: &TimerSpec) -> i64 {
    i64::from(spec.duration_minutes.unwrap_or(0)) * 60
}

/// When the fade or switch of the given day starts. A repeated local time means the first one, and
/// a skipped one the same time after the jump.
fn start_on(spec: &TimerSpec, day: Date, now: &Zoned) -> Option<i64> {
    let (hour, minute) = clock_time(spec.time.as_deref()?)?;
    let zone = now.time_zone();
    let at = zone
        .to_ambiguous_timestamp(day.at(hour, minute, 0, 0))
        .compatible()
        .ok()?
        .as_second();
    // A sunrise ends at its time, the rest start at it.
    Some(match spec.kind {
        TimerKind::Sunrise => at - fade_seconds(spec),
        _ => at,
    })
}

fn days_from(now: &Zoned, offsets: std::ops::RangeInclusive<i64>) -> impl Iterator<Item = Date> {
    let today = now.date();
    offsets.filter_map(move |offset| today.checked_add(offset.days()).ok())
}

fn chosen(spec: &TimerSpec, day: Date) -> bool {
    let weekday = match day.weekday() {
        Day::Monday => Weekday::Mon,
        Day::Tuesday => Weekday::Tue,
        Day::Wednesday => Weekday::Wed,
        Day::Thursday => Weekday::Thu,
        Day::Friday => Weekday::Fri,
        Day::Saturday => Weekday::Sat,
        Day::Sunday => Weekday::Sun,
    };
    spec.days.contains(&weekday)
}

/// The single start of a timer without days, fixed when it is set.
fn once_at(spec: &TimerSpec, now: &Zoned) -> Option<i64> {
    if !spec.days.is_empty() {
        return None;
    }
    let second = now.timestamp().as_second();
    match spec.in_minutes {
        Some(minutes) => Some(second + i64::from(minutes) * 60),
        None => days_from(now, 0..=2)
            .filter_map(|day| start_on(spec, day, now))
            .find(|start| *start >= second),
    }
}

/// The occurrence to handle now: its day (none for a timer without days) and its start.
fn due(timer: &Saved, now: &Zoned) -> Option<(Option<Date>, i64)> {
    if !timer.spec.enabled {
        return None;
    }
    let second = now.timestamp().as_second();
    if timer.spec.days.is_empty() {
        let at = timer.at.filter(|at| *at <= second)?;
        return Some((None, at));
    }
    let today = now.date();
    days_from(now, -1..=1)
        .filter(|day| chosen(&timer.spec, *day))
        // A day already handled, or up to two days before it (a clock set back), is done with.
        .filter(|day| {
            timer.last.is_none_or(|last| {
                *day > last || today.checked_add(2.days()).is_ok_and(|soon| last > soon)
            })
        })
        .filter_map(|day| Some((Some(day), start_on(&timer.spec, day, now)?)))
        .filter(|(_, start)| *start >= timer.armed && *start <= second)
        .last()
}

fn view(data: &Data, timer: &Saved, now: &Zoned) -> Timer {
    let second = now.timestamp().as_second();
    let next = if !timer.spec.enabled {
        None
    } else if timer.spec.days.is_empty() {
        timer.at
    } else {
        days_from(now, 0..=8)
            .filter(|day| chosen(&timer.spec, *day) && timer.last.is_none_or(|last| *day != last))
            .filter_map(|day| start_on(&timer.spec, day, now))
            .find(|start| *start > second)
    };
    let local = |second| {
        let at = jiff::Timestamp::from_second(second).ok()?;
        let at = at.to_zoned(now.time_zone().clone());
        Some(at.strftime("%Y-%m-%dT%H:%M").to_string())
    };
    Timer {
        id: timer.id,
        spec: timer.spec.clone(),
        next: next.and_then(local),
        running: data.jobs.iter().any(|job| {
            job.timer == timer.id && matches!(job.kind, TimerKind::Sleep | TimerKind::Sunrise)
        }),
    }
}
