//! Timers through the public API, with a clock the test moves by hand.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use http_body_util::BodyExt;
use jiff::{SignedDuration, Zoned};
use serde_json::{Value, json};
use torolights_common::{Attributes, Color, LightState, Link, Mode, Power};
use torolights_server::api::{LightEntry, app};
use torolights_server::driver::{DriverError, LightDriver, SetStateFuture};
use torolights_server::secrets::{Secret, Store};
use torolights_server::timers::{Clock, Timers};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

struct Bulb {
    power: Power,
    attributes: Attributes,
    offline: bool,
    /// Delays the next command.
    slow: Option<Duration>,
    sent: Vec<LightState>,
}

#[derive(Clone)]
struct Lamp(Arc<Mutex<Bulb>>);

impl Lamp {
    fn new(power: Power, brightness: Option<u8>) -> Self {
        let attributes = Attributes {
            brightness,
            temperature: brightness.map(|_| 80),
            color: brightness.map(|_| Color {
                hue: 0,
                saturation: 100,
            }),
            mode: brightness.map(|_| Mode::Color),
        };
        Self(Arc::new(Mutex::new(Bulb {
            power,
            attributes,
            offline: false,
            slow: None,
            sent: vec![],
        })))
    }

    fn colour(power: Power) -> Self {
        Self::new(power, Some(80))
    }

    fn sent(&self) -> Vec<Value> {
        let sent = std::mem::take(&mut self.0.lock().unwrap().sent);
        sent.iter()
            .map(|s| serde_json::to_value(s).unwrap())
            .collect()
    }

    fn offline(&self, offline: bool) {
        self.0.lock().unwrap().offline = offline;
    }
}

impl LightDriver for Lamp {
    fn state(&self) -> (Option<Power>, Link) {
        let bulb = self.0.lock().unwrap();
        let link = if bulb.offline {
            Link::Offline
        } else {
            Link::Online
        };
        (Some(bulb.power), link)
    }

    fn attributes(&self) -> Attributes {
        self.0.lock().unwrap().attributes
    }

    fn set_state(&self, change: LightState) -> SetStateFuture<'_> {
        Box::pin(async move {
            let slow = self.0.lock().unwrap().slow.take();
            if let Some(slow) = slow {
                tokio::time::sleep(slow).await;
            }
            let mut bulb = self.0.lock().unwrap();
            bulb.sent.push(change);
            if bulb.offline {
                return Err(DriverError::Offline);
            }
            bulb.power = change.power.unwrap_or(bulb.power);
            bulb.attributes.brightness = change.brightness.or(bulb.attributes.brightness);
            Ok(())
        })
    }
}

#[derive(Clone)]
struct Time(Arc<Mutex<Zoned>>);

impl Time {
    /// 2026-03-02 is a Monday.
    fn at(text: &str) -> Self {
        Self(Arc::new(Mutex::new(text.parse().unwrap())))
    }

    fn set(&self, text: &str) {
        *self.0.lock().unwrap() = text.parse().unwrap();
    }

    fn pass(&self, seconds: i64) {
        let mut now = self.0.lock().unwrap();
        *now = now.checked_add(SignedDuration::from_secs(seconds)).unwrap();
    }

    fn clock(&self) -> Clock {
        let time = self.clone();
        Arc::new(move || time.0.lock().unwrap().clone())
    }
}

struct Server {
    router: Router,
    timers: Arc<Timers>,
    time: Time,
    desk: Lamp,
    bed: Lamp,
}

fn server_with(time: Time, desk: Lamp, bed: Lamp, store: Option<Store>) -> Server {
    let entry = |id: &str, lamp: &Lamp| LightEntry {
        id: id.into(),
        name: id.into(),
        driver: Box::new(lamp.clone()),
    };
    let lights = vec![entry("desk", &desk), entry("bed", &bed)];
    let (router, timers) = app(Secret::new(TOKEN), lights, store, time.clock());
    Server {
        router,
        timers,
        time,
        desk,
        bed,
    }
}

fn server(now: &str) -> Server {
    let lamp = || Lamp::colour(Power::Off);
    server_with(Time::at(now), lamp(), lamp(), None)
}

const MONDAY: &str = "2026-03-02T06:00:00-03:00[America/Santiago]";

impl Server {
    async fn call(&self, method: &str, uri: &str, body: Value) -> (u16, Value) {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn add(&self, spec: Value) -> u64 {
        let (status, body) = self.call("POST", "/api/timers", spec).await;
        assert_eq!(status, 200, "{body}");
        body["id"].as_u64().unwrap()
    }

    async fn timers(&self) -> Value {
        self.call("GET", "/api/timers", Value::Null).await.1
    }

    /// Moves to `now` and lets the timers act.
    async fn at(&self, now: &str) {
        self.time.set(now);
        self.timers.tick().await;
    }

    /// Ticks once a second for `seconds`.
    async fn run(&self, seconds: u32) {
        for _ in 0..seconds {
            self.time.pass(1);
            self.timers.tick().await;
        }
    }
}

fn day(time: &str) -> String {
    format!("2026-03-02T{time}-03:00[America/Santiago]")
}

fn on() -> Value {
    json!({"power": "on"})
}

fn off() -> Value {
    json!({"power": "off"})
}

#[tokio::test]
async fn timers_are_created_listed_replaced_and_deleted() {
    let s = server(MONDAY);
    assert_eq!(s.timers().await, json!([]));
    let spec = json!({"kind": "on", "light": "desk", "time": "07:30", "days": ["mon", "fri"]});
    let (status, body) = s.call("POST", "/api/timers", spec).await;
    let mut stored = json!({"kind": "on", "light": "desk", "time": "07:30",
                            "days": ["mon", "fri"], "enabled": true});
    let view = json!({"id": 1, "spec": stored, "next": "2026-03-02T07:30", "running": false});
    assert_eq!((status, &body), (200, &view));
    assert_eq!(s.timers().await, json!([view]));

    stored["enabled"] = json!(false);
    let (status, body) = s.call("PUT", "/api/timers/1", stored.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"id": 1, "spec": stored, "next": null, "running": false})
    );
    s.at(&day("07:30:00")).await;
    assert!(s.desk.sent().is_empty());

    assert_eq!(
        s.call("DELETE", "/api/timers/1", Value::Null).await,
        (200, json!([]))
    );
}

#[tokio::test]
async fn invalid_timers_are_refused_and_their_number_is_bounded() {
    let s = server(MONDAY);
    let good = json!({"kind": "off", "time": "07:00"});
    for (method, uri, body, status, code) in [
        ("POST", "/api/timers", json!({}), 400, "bad_request"),
        (
            "POST",
            "/api/timers",
            json!({"kind": "off", "time": "7"}),
            400,
            "bad_request",
        ),
        (
            "POST",
            "/api/timers",
            json!({"kind": "off", "time": "07:00", "x": 1}),
            400,
            "bad_request",
        ),
        (
            "POST",
            "/api/timers",
            json!({"kind": "off", "time": "07:00", "light": "no"}),
            404,
            "light_not_found",
        ),
        ("PUT", "/api/timers/9", good.clone(), 404, "timer_not_found"),
        (
            "DELETE",
            "/api/timers/9",
            Value::Null,
            404,
            "timer_not_found",
        ),
        ("PUT", "/api/timers/x", good.clone(), 400, "bad_request"),
        ("PATCH", "/api/timers", Value::Null, 405, "bad_request"),
    ] {
        let (got, answer) = s.call(method, uri, body).await;
        assert_eq!((got, &answer["code"]), (status, &json!(code)), "{uri}");
    }
    for _ in 0..32 {
        s.add(good.clone()).await;
    }
    let (status, body) = s.call("POST", "/api/timers", good).await;
    assert_eq!((status, &body["code"]), (400, &json!("too_many_timers")));

    let request = Request::get("/api/timers").body(Body::empty()).unwrap();
    let response = s.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn switches_all_lights_on_the_chosen_days_only_once_each() {
    let s = server(MONDAY);
    s.add(json!({"kind": "on", "time": "07:00", "days": ["mon", "wed"]}))
        .await;
    s.at(&day("06:59:59")).await;
    assert!(s.desk.sent().is_empty());
    s.at(&day("07:00:00")).await;
    assert_eq!((s.desk.sent(), s.bed.sent()), (vec![on()], vec![on()]));
    s.run(30).await;
    s.at(&day("06:59:00")).await; // the clock was set back
    s.at(&day("07:00:30")).await;
    assert!(s.desk.sent().is_empty());
    s.at("2026-03-03T07:00:00-03:00[America/Santiago]").await; // Tuesday
    assert!(s.desk.sent().is_empty());
    assert_eq!(s.timers().await[0]["next"], json!("2026-03-04T07:00"));
    s.at("2026-03-04T07:00:00-03:00[America/Santiago]").await;
    assert_eq!(s.desk.sent(), vec![on()]);
}

#[tokio::test]
async fn a_timer_without_days_runs_once_and_disables_itself() {
    let s = server(MONDAY);
    s.add(json!({"kind": "off", "light": "bed", "time": "05:00"}))
        .await;
    assert_eq!(s.timers().await[0]["next"], json!("2026-03-03T05:00"));
    s.at("2026-03-03T05:00:00-03:00[America/Santiago]").await;
    assert_eq!((s.bed.sent(), s.desk.sent()), (vec![off()], vec![]));
    assert_eq!(s.timers().await[0]["spec"]["enabled"], json!(false));
    s.at("2026-03-04T05:00:00-03:00[America/Santiago]").await;
    assert!(s.bed.sent().is_empty());
}

#[tokio::test]
async fn more_than_five_minutes_late_is_skipped() {
    let s = server(MONDAY);
    s.add(json!({"kind": "on", "light": "desk", "time": "07:00", "days": ["mon"]}))
        .await;
    s.add(json!({"kind": "on", "light": "bed", "time": "07:00"}))
        .await;
    s.at(&day("07:05:01")).await;
    assert_eq!((s.desk.sent(), s.bed.sent()), (vec![], vec![]));
    assert_eq!(s.timers().await[1]["spec"]["enabled"], json!(false));

    let s = server(MONDAY);
    s.add(json!({"kind": "on", "light": "desk", "time": "07:00"}))
        .await;
    s.at(&day("07:05:00")).await;
    assert_eq!(s.desk.sent(), vec![on()]);
}

#[tokio::test]
async fn a_repeated_hour_fires_once_and_a_missing_hour_still_fires() {
    // New York repeats 01:00 to 02:00 on 2026-11-01 and skips 02:00 to 03:00 on 2026-03-08.
    let s = server("2026-11-01T00:00:00-04:00[America/New_York]");
    s.add(json!({"kind": "on", "light": "desk", "time": "01:30", "days": ["sun"]}))
        .await;
    s.at("2026-11-01T01:30:00-04:00[America/New_York]").await;
    assert_eq!(s.desk.sent(), vec![on()]);
    s.at("2026-11-01T01:30:00-05:00[America/New_York]").await;
    assert!(s.desk.sent().is_empty());

    let s = server("2026-03-08T00:00:00-05:00[America/New_York]");
    s.add(json!({"kind": "on", "light": "desk", "time": "02:30", "days": ["sun"]}))
        .await;
    s.at("2026-03-08T03:30:00-04:00[America/New_York]").await;
    assert_eq!(s.desk.sent(), vec![on()]);
}

#[tokio::test]
async fn sleep_dims_at_a_modest_rate_and_then_switches_off() {
    let time = Time::at(MONDAY);
    let s = server_with(
        time,
        Lamp::colour(Power::On),
        Lamp::new(Power::On, None),
        None,
    );
    s.add(json!({"kind": "sleep", "in_minutes": 1, "duration_minutes": 10}))
        .await;
    s.run(59).await;
    assert!(s.desk.sent().is_empty());
    s.run(1 + 300).await;
    let steps = s.desk.sent();
    assert!((30..=61).contains(&steps.len()), "{}", steps.len());
    assert_eq!(steps[0], json!({"brightness": 80}));
    assert_eq!(steps.last().unwrap(), &json!({"brightness": 41}));
    assert_eq!(s.timers().await[0]["running"], json!(true));
    assert!(s.bed.sent().is_empty());
    s.run(300).await;
    assert_eq!(s.desk.sent().last().unwrap(), &off());
    assert_eq!(s.bed.sent(), vec![off()]);
    assert_eq!(s.timers().await[0]["running"], json!(false));
}

#[tokio::test]
async fn sleep_never_switches_a_light_on() {
    let s = server(MONDAY);
    s.add(json!({"kind": "sleep", "in_minutes": 0, "duration_minutes": 5}))
        .await;
    s.run(400).await;
    assert_eq!((s.desk.sent(), s.bed.sent()), (vec![], vec![]));
}

#[tokio::test]
async fn sunrise_starts_dim_and_warm_and_is_full_at_its_time() {
    let lamp = Lamp::new(Power::Off, None);
    let s = server_with(Time::at(MONDAY), Lamp::colour(Power::Off), lamp, None);
    s.add(json!({"kind": "sunrise", "time": "07:00", "duration_minutes": 10}))
        .await;
    assert_eq!(s.timers().await[0]["next"], json!("2026-03-02T06:50"));
    s.at(&day("06:50:00")).await;
    assert_eq!(
        s.desk.sent(),
        vec![json!({"power": "on", "brightness": 1, "temperature": 0})]
    );
    s.run(300).await;
    let steps = s.desk.sent();
    assert_eq!(steps.last().unwrap(), &json!({"brightness": 51}));
    assert!(s.bed.sent().is_empty());
    s.run(300).await;
    assert_eq!(s.desk.sent().last().unwrap(), &json!({"brightness": 100}));
    assert_eq!(s.bed.sent(), vec![on()]);
    s.run(30).await;
    assert!(s.desk.sent().is_empty());
}

#[tokio::test]
async fn a_manual_order_stops_the_fade_of_that_light_only() {
    for (uri, body) in [
        ("/api/lights/desk/power", json!({"power": "on"})),
        ("/api/lights/desk/state", json!({"brightness": 90})),
    ] {
        let lamp = || Lamp::colour(Power::On);
        let s = server_with(Time::at(MONDAY), lamp(), lamp(), None);
        s.add(json!({"kind": "sleep", "in_minutes": 0, "duration_minutes": 5}))
            .await;
        s.run(30).await;
        s.desk.sent();
        assert_eq!(s.call("PUT", uri, body.clone()).await.0, 200);
        assert_eq!(s.desk.sent(), vec![body]);
        s.bed.sent();
        s.run(400).await;
        assert!(s.desk.sent().is_empty());
        assert_eq!(s.bed.sent().last().unwrap(), &off());
    }
}

#[tokio::test]
async fn a_step_already_on_its_way_never_lands_after_a_manual_order() {
    let lamp = || Lamp::colour(Power::On);
    let s = server_with(Time::at(MONDAY), lamp(), lamp(), None);
    s.add(json!({"kind": "sleep", "light": "desk", "in_minutes": 0, "duration_minutes": 5}))
        .await;
    s.desk.0.lock().unwrap().slow = Some(Duration::from_millis(100));
    let timers = s.timers.clone();
    let tick = tokio::spawn(async move { timers.tick().await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    s.call("PUT", "/api/lights/desk/state", json!({"brightness": 90}))
        .await;
    tick.await.unwrap();
    assert_eq!(
        s.desk.sent(),
        vec![json!({"brightness": 80}), json!({"brightness": 90})]
    );
}

#[tokio::test]
async fn deleting_or_disabling_a_timer_stops_its_fade() {
    for method in ["DELETE", "PUT"] {
        let lamp = || Lamp::colour(Power::On);
        let s = server_with(Time::at(MONDAY), lamp(), lamp(), None);
        s.add(json!({"kind": "sleep", "in_minutes": 0, "duration_minutes": 5}))
            .await;
        s.run(30).await;
        s.desk.sent();
        let body = json!({"kind": "sleep", "in_minutes": 0, "duration_minutes": 5,
                          "enabled": false});
        let body = if method == "PUT" { body } else { Value::Null };
        assert_eq!(s.call(method, "/api/timers/1", body).await.0, 200);
        s.run(400).await;
        assert!(s.desk.sent().is_empty());
    }
}

#[tokio::test]
async fn a_failed_step_is_retried_and_the_final_off_only_for_a_while() {
    let lamp = || Lamp::colour(Power::On);
    let s = server_with(Time::at(MONDAY), lamp(), lamp(), None);
    s.add(json!({"kind": "off", "time": "07:00"})).await;
    s.desk.offline(true);
    s.bed.offline(true);
    s.at(&day("07:00:00")).await;
    s.run(20).await;
    s.desk.offline(false);
    s.run(10).await;
    assert!(s.desk.sent().len() >= 2);
    assert_eq!(s.desk.state().0, Some(Power::Off));
    s.run(200).await;
    s.bed.sent();
    s.bed.offline(false);
    s.run(30).await;
    assert!(s.bed.sent().is_empty());
}

#[tokio::test]
async fn timers_and_running_fades_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = || Some(Store::new(dir.path()));
    let lamp = || Lamp::colour(Power::On);
    let s = server_with(Time::at(MONDAY), lamp(), lamp(), store());
    s.add(json!({"kind": "sleep", "time": "07:00", "duration_minutes": 60, "days": ["mon"]}))
        .await;
    s.at(&day("07:00:00")).await;
    s.call("PUT", "/api/lights/bed/power", on()).await;

    // Back within the window: the right level, and the light touched by hand stays out.
    let again = server_with(Time::at(&day("07:30:00")), lamp(), lamp(), store());
    again.timers.tick().await;
    assert_eq!(again.desk.sent(), vec![json!({"brightness": 41})]);
    assert!(again.bed.sent().is_empty());
    assert_eq!(again.timers().await[0]["spec"]["time"], json!("07:00"));

    // Back after the window: nothing.
    let late = server_with(Time::at(&day("08:10:00")), lamp(), lamp(), store());
    late.timers.tick().await;
    assert!(late.desk.sent().is_empty());
    assert_eq!(late.timers().await[0]["running"], json!(false));
}

#[tokio::test]
async fn a_damaged_file_is_kept_and_does_not_stop_the_server() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("timers.json"), "{oops").unwrap();
    let lamp = || Lamp::colour(Power::On);
    let s = server_with(
        Time::at(MONDAY),
        lamp(),
        lamp(),
        Some(Store::new(dir.path())),
    );
    assert_eq!(s.timers().await, json!([]));
    s.add(json!({"kind": "off", "time": "07:00"})).await;
    let kept = std::fs::read_to_string(dir.path().join("timers.json.corrupt-1")).unwrap();
    assert_eq!(kept, "{oops");
    let saved = std::fs::read_to_string(dir.path().join("timers.json")).unwrap();
    assert!(saved.contains("07:00"), "{saved}");
    assert!(!saved.contains(TOKEN));
}

#[tokio::test]
async fn a_timer_that_cannot_be_saved_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let lamp = || Lamp::colour(Power::On);
    let s = server_with(
        Time::at(MONDAY),
        lamp(),
        lamp(),
        Some(Store::new(dir.path())),
    );
    // A directory where the temporary file goes makes every save fail.
    std::fs::create_dir(dir.path().join("timers.json.tmp")).unwrap();
    let spec = json!({"kind": "off", "time": "07:00"});
    let (status, body) = s.call("POST", "/api/timers", spec).await;
    assert_eq!((status, &body["code"]), (500, &json!("internal")));
    assert_eq!(s.timers().await, json!([]));
}

#[tokio::test]
async fn changes_are_refused_when_the_file_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("timers.json")).unwrap();
    let lamp = || Lamp::colour(Power::On);
    let s = server_with(
        Time::at(MONDAY),
        lamp(),
        lamp(),
        Some(Store::new(dir.path())),
    );
    let spec = json!({"kind": "off", "time": "07:00"});
    let (status, body) = s.call("POST", "/api/timers", spec).await;
    assert_eq!((status, &body["code"]), (500, &json!("internal")), "{body}");
    assert_eq!(s.timers().await, json!([]));
}
