//! Music sync through the public API, with paused time.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use http_body_util::BodyExt;
use jiff::Zoned;
use serde_json::{Value, json};
use tokio::time::{Instant, advance, sleep, timeout};
use torolights_common::{Attributes, Color, LightState, Link, Mode, Power};
use torolights_server::api::{LightEntry, app, router};
use torolights_server::driver::{LightDriver, SendFuture, SetStateFuture};
use torolights_server::secrets::Secret;
use torolights_server::timers::{Clock, Timers};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct Seen {
    frames: Vec<LightState>,
    /// Commands that ran to the end.
    commands: Vec<LightState>,
    /// How long a command takes.
    delay: Duration,
    /// The next frames are dropped, as by a busy bulb.
    drop_frames: bool,
}

/// Off, showing warm white at 40%.
struct Lamp(Arc<Mutex<Seen>>);

impl LightDriver for Lamp {
    fn state(&self) -> (Option<Power>, Link) {
        (Some(Power::Off), Link::Online)
    }
    fn attributes(&self) -> Attributes {
        Attributes {
            brightness: Some(40),
            temperature: Some(10),
            color: Some(Color {
                hue: 0,
                saturation: 100,
            }),
            mode: Some(Mode::White),
        }
    }
    fn set_state(&self, change: LightState) -> SetStateFuture<'_> {
        Box::pin(async move {
            let delay = self.0.lock().unwrap().delay;
            if !delay.is_zero() {
                sleep(delay).await;
            }
            self.0.lock().unwrap().commands.push(change);
            Ok(())
        })
    }
    fn send_frame(&self, change: LightState) -> SendFuture<'_> {
        let mut seen = self.0.lock().unwrap();
        let sent = !seen.drop_frames;
        if sent {
            seen.frames.push(change);
        }
        Box::pin(async move { sent })
    }
}

fn lamp() -> (Router, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let light = LightEntry {
        id: "desk".into(),
        name: "Escritorio".into(),
        driver: Box::new(Lamp(seen.clone())),
    };
    (router(Secret::new(TOKEN), vec![light]), seen)
}

async fn send(app: &Router, method: &str, uri: &str, body: &str) -> (u16, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    // Lets the spawned sends run.
    sleep(Duration::from_millis(1)).await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn start(app: &Router) -> String {
    let (status, body) = send(app, "POST", "/api/sync", "").await;
    assert_eq!((status, &body["lights"]), (200, &json!(["desk"])), "{body}");
    format!("/api/sync/{}", body["session"])
}

fn frame(seq: u64, brightness: u8) -> String {
    json!({"seq": seq, "hue": 200, "saturation": 90, "brightness": brightness}).to_string()
}

fn restored() -> LightState {
    LightState {
        power: Some(Power::Off),
        brightness: Some(40),
        temperature: Some(10),
        color: None,
        mode: Some(Mode::White),
    }
}

async fn next_frame(app: &Router, uri: &str, seq: u64, brightness: u8) -> u16 {
    advance(Duration::from_millis(120)).await;
    send(app, "PUT", uri, &frame(seq, brightness)).await.0
}

#[tokio::test(start_paused = true)]
async fn frames_are_limited_capped_and_ordered() {
    let (app, seen) = lamp();
    let uri = start(&app).await;
    assert_eq!(next_frame(&app, &uri, 1, 100).await, 204);
    // Too soon: dropped.
    assert_eq!(send(&app, "PUT", &uri, &frame(2, 100)).await.0, 204);
    // Late: dropped.
    assert_eq!(next_frame(&app, &uri, 1, 100).await, 204);
    assert_eq!(next_frame(&app, &uri, 3, 100).await, 204);
    let seen = seen.lock().unwrap();
    let levels: Vec<_> = seen.frames.iter().map(|f| f.brightness.unwrap()).collect();
    assert_eq!(levels, [18, 26]);
    assert_eq!(seen.frames[0].power, Some(Power::On));
    assert!(seen.commands.is_empty());
}

#[tokio::test(start_paused = true)]
async fn stopping_restores_and_later_frames_change_nothing() {
    let (app, seen) = lamp();
    let uri = start(&app).await;
    next_frame(&app, &uri, 1, 50).await;
    assert_eq!(send(&app, "DELETE", &uri, "").await.0, 204);
    assert_eq!(seen.lock().unwrap().commands, [restored()]);
    assert_eq!(next_frame(&app, &uri, 2, 50).await, 404);
    assert_eq!(
        send(&app, "DELETE", &uri, "").await.1["code"],
        "sync_not_found"
    );
    assert_eq!(seen.lock().unwrap().frames.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn frames_that_stop_coming_end_the_session() {
    let (app, seen) = lamp();
    let uri = start(&app).await;
    sleep(Duration::from_secs(2)).await;
    assert!(seen.lock().unwrap().commands.is_empty());
    sleep(Duration::from_secs(2)).await;
    assert_eq!(seen.lock().unwrap().commands, [restored()]);
    assert_eq!(next_frame(&app, &uri, 1, 50).await, 404);
}

#[tokio::test(start_paused = true)]
async fn a_second_session_keeps_the_state_from_before_the_first() {
    let (app, seen) = lamp();
    start(&app).await;
    let uri = start(&app).await;
    send(&app, "DELETE", &uri, "").await;
    assert_eq!(seen.lock().unwrap().commands, [restored(), restored()]);
}

#[tokio::test(start_paused = true)]
async fn a_manual_command_ends_it_without_restoring() {
    let (app, seen) = lamp();
    let uri = start(&app).await;
    let power = send(&app, "PUT", "/api/lights/desk/power", r#"{"power":"on"}"#).await;
    assert_eq!(power.0, 200);
    assert_eq!(next_frame(&app, &uri, 1, 50).await, 404);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.commands.len(), 1);
    assert!(seen.frames.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_timer_step_takes_the_light_from_sync() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let light = LightEntry {
        id: "desk".into(),
        name: "Escritorio".into(),
        driver: Box::new(Lamp(seen.clone())),
    };
    let now: Arc<Mutex<Zoned>> = Arc::new(Mutex::new("2026-03-02T22:00:00[UTC]".parse().unwrap()));
    let clock: Clock = {
        let now = now.clone();
        Arc::new(move || now.lock().unwrap().clone())
    };
    let (app, timers) = app(Secret::new(TOKEN), vec![light], None, clock);
    let spec = r#"{"kind":"on","time":"23:00"}"#;
    assert_eq!(send(&app, "POST", "/api/timers", spec).await.0, 200);
    let uri = start(&app).await;
    *now.lock().unwrap() = "2026-03-02T23:00:01[UTC]".parse().unwrap();
    timers.tick().await;
    assert_eq!(next_frame(&app, &uri, 1, 50).await, 404);
    assert!(seen.lock().unwrap().frames.is_empty());
}

#[tokio::test]
async fn sync_needs_the_token_and_a_valid_frame() {
    let (app, _) = lamp();
    let request = Request::post("/api/sync").body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 401);
    let uri = start(&app).await;
    for bad in [frame(1, 0), frame(1, 101), "{}".into()] {
        assert_eq!(send(&app, "PUT", &uri, &bad).await.0, 400, "{bad}");
    }
}

type Timed = (Router, Arc<Timers>, Arc<Mutex<Zoned>>, Arc<Mutex<Seen>>);

/// A lamp behind an app whose timers run on a settable clock.
fn timed() -> Timed {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let light = LightEntry {
        id: "desk".into(),
        name: "Escritorio".into(),
        driver: Box::new(Lamp(seen.clone())),
    };
    let now: Arc<Mutex<Zoned>> = Arc::new(Mutex::new("2026-03-02T22:00:00[UTC]".parse().unwrap()));
    let clock: Clock = {
        let now = now.clone();
        Arc::new(move || now.lock().unwrap().clone())
    };
    let (router, timers) = app(Secret::new(TOKEN), vec![light], None, clock);
    (router, timers, now, seen)
}

/// Off light: a sunrise drives it with steps far apart.
const SUNRISE: &str = r#"{"kind":"sunrise","time":"23:00","duration_minutes":60}"#;

#[tokio::test(start_paused = true)]
async fn sync_does_not_take_a_light_a_timer_is_driving() {
    let (app, timers, now, _) = timed();
    assert_eq!(send(&app, "POST", "/api/timers", SUNRISE).await.0, 200);
    *now.lock().unwrap() = "2026-03-02T22:00:01[UTC]".parse().unwrap();
    timers.tick().await;
    let (status, body) = send(&app, "POST", "/api/sync", "").await;
    assert_eq!(
        (status, &body["code"]),
        (400, &json!("unsupported")),
        "{body}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_starting_timer_takes_the_light_before_its_first_command() {
    let (app, timers, now, seen) = timed();
    // A sleep fade of an off light never sends anything.
    let spec = r#"{"kind":"sleep","time":"23:00","duration_minutes":60}"#;
    assert_eq!(send(&app, "POST", "/api/timers", spec).await.0, 200);
    let uri = start(&app).await;
    *now.lock().unwrap() = "2026-03-02T23:00:01[UTC]".parse().unwrap();
    timers.tick().await;
    assert_eq!(next_frame(&app, &uri, 1, 50).await, 404);
    assert!(seen.lock().unwrap().frames.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_session_started_during_a_manual_command_waits_for_it() {
    let (app, seen) = lamp();
    seen.lock().unwrap().delay = Duration::from_millis(500);
    let manual = tokio::spawn({
        let app = app.clone();
        async move { send(&app, "PUT", "/api/lights/desk/power", r#"{"power":"on"}"#).await }
    });
    sleep(Duration::from_millis(10)).await;
    let began = Instant::now();
    start(&app).await;
    assert!(began.elapsed() >= Duration::from_millis(480));
    assert_eq!(manual.await.unwrap().0, 200);
}

#[tokio::test(start_paused = true)]
async fn a_disconnect_during_delete_still_restores() {
    let (app, seen) = lamp();
    let uri = start(&app).await;
    seen.lock().unwrap().delay = Duration::from_millis(500);
    let cut = timeout(Duration::from_millis(100), send(&app, "DELETE", &uri, "")).await;
    assert!(cut.is_err());
    sleep(Duration::from_secs(1)).await;
    assert_eq!(seen.lock().unwrap().commands, [restored()]);
}

#[tokio::test(start_paused = true)]
async fn restarting_sessions_cannot_make_the_light_flash() {
    let (app, seen) = lamp();
    let began = Instant::now();
    for round in 0..40 {
        let uri = start(&app).await;
        let frame = json!({"seq": 1, "hue": (round % 2) * 180, "saturation": 90,
                           "brightness": 100});
        advance(Duration::from_millis(120)).await;
        send(&app, "PUT", &uri, &frame.to_string()).await;
        send(&app, "DELETE", &uri, "").await;
    }
    let seen = seen.lock().unwrap();
    // At most one excursion from the restored state per second.
    let most = began.elapsed().as_secs() as usize + 1;
    assert!(seen.frames.len() <= most, "{} > {most}", seen.frames.len());
    assert!(seen.frames.len() > 1);
    for pair in seen.frames.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert!(a.brightness.unwrap().abs_diff(b.brightness.unwrap()) <= 8);
        let turn = a.color.unwrap().hue.abs_diff(b.color.unwrap().hue);
        assert!(turn.min(360 - turn) <= 12, "{a:?} {b:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_dropped_frame_does_not_move_the_limit() {
    let (app, seen) = lamp();
    let uri = start(&app).await;
    next_frame(&app, &uri, 1, 100).await;
    seen.lock().unwrap().drop_frames = true;
    next_frame(&app, &uri, 2, 100).await;
    next_frame(&app, &uri, 3, 100).await;
    seen.lock().unwrap().drop_frames = false;
    next_frame(&app, &uri, 4, 100).await;
    let levels: Vec<_> = seen
        .lock()
        .unwrap()
        .frames
        .iter()
        .map(|f| f.brightness)
        .collect();
    assert_eq!(levels, [Some(18), Some(26)]);
}
