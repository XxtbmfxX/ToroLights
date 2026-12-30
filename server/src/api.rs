//! HTTP contract of `docs/api.md`.

use std::sync::{Arc, Mutex, RwLock};

use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use subtle::ConstantTimeEq;
use torolights_common::{
    ApiError, ErrorCode, Health, Light, LightState, Link, Mode, Power, SaveScene, Scene, SetName,
    SetPower, Timer, TimerSpec, light_name,
    music::{SyncFrame, SyncSession},
};
use tracing::warn;

use crate::driver::{DriverError, LightDriver};
use crate::secrets::{Secret, Store};
use crate::sync::MusicSync;
use crate::timers::{Clock, TimerError, Timers, system_clock};

pub struct LightEntry {
    /// Public slug.
    pub id: String,
    pub name: String,
    pub driver: Box<dyn LightDriver>,
}

struct App {
    lights: Arc<Vec<LightEntry>>,
    timers: Arc<Timers>,
    sync: Arc<MusicSync>,
    /// Current names, in the order of `lights`.
    names: Vec<RwLock<String>>,
    /// Held while saving, so what is saved and what is served cannot end up different.
    saving: Mutex<()>,
    /// The scene saved by the user.
    scene: RwLock<Option<LightState>>,
    /// Absent when nothing outlives the server.
    store: Option<Store>,
}

impl App {
    fn find(&self, id: &str) -> Result<usize, Failure> {
        let found = self.lights.iter().position(|light| light.id == id);
        found.ok_or(Failure(
            StatusCode::NOT_FOUND,
            ErrorCode::LightNotFound,
            "no light has this id",
        ))
    }

    fn view(&self, index: usize) -> Light {
        let light = &self.lights[index];
        let (power, link) = light.driver.state();
        Light {
            id: light.id.clone(),
            name: self.names[index].read().unwrap().clone(),
            power,
            link,
            attributes: light.driver.attributes(),
        }
    }
}

type Shared = State<Arc<App>>;

/// New names, scenes and timers last until the server stops. Nothing runs the timers.
pub fn router(token: Secret, lights: Vec<LightEntry>) -> Router {
    app(token, lights, None, system_clock()).0
}

pub fn router_saving(token: Secret, lights: Vec<LightEntry>, store: Store) -> Router {
    app(token, lights, Some(store), system_clock()).0
}

/// The API, and its timers for the caller to run.
pub fn app(
    token: Secret,
    lights: Vec<LightEntry>,
    store: Option<Store>,
    clock: Clock,
) -> (Router, Arc<Timers>) {
    let lights = Arc::new(lights);
    let sync = MusicSync::new(lights.clone());
    let timers = Timers::new(lights.clone(), sync.clone(), store.clone(), clock);
    let names = lights
        .iter()
        .map(|light| RwLock::new(light.name.clone()))
        .collect();
    // A damaged scene must not stop the server: the user can save it again.
    let scene = store.as_ref().and_then(|store| {
        store.load_scene().unwrap_or_else(|error| {
            warn!("{error}");
            None
        })
    });
    let protected = Router::new()
        .route("/api/lights", get(list_lights))
        .route("/api/lights/{id}/power", put(set_power))
        .route("/api/lights/{id}/name", put(set_name))
        .route("/api/lights/{id}/state", put(set_state))
        .route("/api/scenes", get(list_scenes))
        .route("/api/scenes/custom", put(save_scene))
        .route("/api/timers", get(list_timers).post(add_timer))
        .route("/api/timers/{id}", delete(delete_timer).put(set_timer))
        .route("/api/sync", post(start_sync))
        .route("/api/sync/{session}", put(sync_frame).delete(stop_sync))
        .fallback(async || {
            Failure(
                StatusCode::NOT_FOUND,
                ErrorCode::BadRequest,
                "unknown route",
            )
        })
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(Arc::new(token), authorize));
    let router = Router::new()
        .route("/api/health", get(health).fallback(method_not_allowed))
        .merge(protected)
        .with_state(Arc::new(App {
            lights,
            timers: timers.clone(),
            sync,
            names,
            saving: Mutex::new(()),
            scene: RwLock::new(scene),
            store,
        }));
    (router, timers)
}

struct Failure(StatusCode, ErrorCode, &'static str);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let Self(status, code, message) = self;
        let message = message.into();
        (status, Json(ApiError { code, message })).into_response()
    }
}

impl From<DriverError> for Failure {
    fn from(error: DriverError) -> Self {
        let (status, code) = match error {
            DriverError::Offline => (StatusCode::SERVICE_UNAVAILABLE, ErrorCode::LightOffline),
            DriverError::AuthFailed => (StatusCode::BAD_GATEWAY, ErrorCode::LightAuthFailed),
            DriverError::NotConfirmed => (StatusCode::GATEWAY_TIMEOUT, ErrorCode::NotConfirmed),
            DriverError::Unsupported => (StatusCode::BAD_REQUEST, ErrorCode::Unsupported),
        };
        Self(status, code, error.message())
    }
}

async fn authorize(State(token): State<Arc<Secret>>, request: Request, next: Next) -> Response {
    let given = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "));
    // Only the length can leak through timing, and it is public.
    if given.is_some_and(|given| given.ct_eq(token.expose().as_bytes()).into()) {
        next.run(request).await
    } else {
        Failure(
            StatusCode::UNAUTHORIZED,
            ErrorCode::Unauthorized,
            "missing or wrong token",
        )
        .into_response()
    }
}

async fn method_not_allowed() -> Failure {
    Failure(
        StatusCode::METHOD_NOT_ALLOWED,
        ErrorCode::BadRequest,
        "method not allowed",
    )
}

async fn health() -> Json<Health> {
    Json(Health {
        name: "torolights".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

async fn list_lights(State(app): Shared) -> Json<Vec<Light>> {
    Json((0..app.lights.len()).map(|index| app.view(index)).collect())
}

fn bad_request(message: &'static str) -> Failure {
    Failure(StatusCode::BAD_REQUEST, ErrorCode::BadRequest, message)
}

async fn set_power(
    State(app): Shared,
    id: Result<Path<String>, PathRejection>,
    body: Result<Json<SetPower>, JsonRejection>,
) -> Result<Json<Light>, Failure> {
    let Path(id) = id.map_err(|_| bad_request("invalid light id"))?;
    let Json(SetPower { power }) =
        body.map_err(|_| bad_request(r#"expected JSON {"power":"on"} or {"power":"off"}"#))?;
    let index = app.find(&id)?;
    let turn = app.timers.manual(index).await;
    let music = app.sync.release(index).await;
    app.lights[index].driver.set_power(power).await?;
    drop((turn, music));
    Ok(Json(Light {
        power: Some(power),
        link: Link::Online,
        ..app.view(index)
    }))
}

async fn set_name(
    State(app): Shared,
    id: Result<Path<String>, PathRejection>,
    body: Result<Json<SetName>, JsonRejection>,
) -> Result<Json<Light>, Failure> {
    let Path(id) = id.map_err(|_| bad_request("invalid light id"))?;
    let Json(SetName { name }) =
        body.map_err(|_| bad_request(r#"expected JSON {"name":"..."}"#))?;
    let index = app.find(&id)?;
    let name = light_name(&name)
        .ok_or(Failure(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidName,
            "the name must have 1 to 32 characters and no control characters",
        ))?
        .to_owned();
    save(&app, "the name could not be saved", move |app| {
        if let Some(store) = &app.store {
            store.rename_light(&id, &name)?;
        }
        *app.names[index].write().unwrap() = name;
        Ok(())
    })
    .await?;
    Ok(Json(app.view(index)))
}

/// Runs `change` off the async threads: it waits for the disk and for other processes using the
/// files.
async fn save(
    app: &Arc<App>,
    failure: &'static str,
    change: impl FnOnce(&App) -> Result<(), String> + Send + 'static,
) -> Result<(), Failure> {
    let app = app.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let _turn = app.saving.lock().unwrap();
        change(&app)
    })
    .await;
    saved
        .map_err(|error| error.to_string())
        .and_then(|result| result)
        .map_err(|error| {
            warn!("cannot save: {error}");
            Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::Internal,
                failure,
            )
        })
}

async fn set_state(
    State(app): Shared,
    id: Result<Path<String>, PathRejection>,
    body: Result<Json<LightState>, JsonRejection>,
) -> Result<Json<Light>, Failure> {
    let Path(id) = id.map_err(|_| bad_request("invalid light id"))?;
    let Json(change) = body.map_err(|_| bad_request("expected a JSON object with a state"))?;
    if let Some(problem) = change.problem() {
        return Err(bad_request(problem));
    }
    let index = app.find(&id)?;
    let turn = app.timers.manual(index).await;
    let music = app.sync.release(index).await;
    app.lights[index].driver.set_state(change).await?;
    drop((turn, music));
    let light = app.view(index);
    Ok(Json(Light {
        power: change.power.or(light.power),
        link: Link::Online,
        ..light
    }))
}

fn scene(id: &str, name: &str, state: LightState) -> Scene {
    Scene {
        id: id.into(),
        name: name.into(),
        state,
    }
}

fn custom_scene(state: LightState) -> Scene {
    scene("custom", "Mi escena", state)
}

async fn list_scenes(State(app): Shared) -> Json<Vec<Scene>> {
    let white = |brightness, temperature| LightState {
        power: Some(Power::On),
        brightness: Some(brightness),
        temperature: Some(temperature),
        color: None,
        mode: Some(Mode::White),
    };
    let mut scenes = vec![
        scene("reading", "Lectura", white(100, 60)),
        scene("cinema", "Cine", white(20, 15)),
        scene("sleep", "Dormir", white(5, 0)),
    ];
    scenes.extend(app.scene.read().unwrap().map(custom_scene));
    Json(scenes)
}

async fn save_scene(
    State(app): Shared,
    body: Result<Json<SaveScene>, JsonRejection>,
) -> Result<Json<Scene>, Failure> {
    let Json(SaveScene { light }) =
        body.map_err(|_| bad_request(r#"expected JSON {"light":"..."}"#))?;
    let driver = &app.lights[app.find(&light)?].driver;
    let (power, link) = driver.state();
    match link {
        Link::Online => {}
        Link::Offline => return Err(DriverError::Offline.into()),
        Link::AuthFailed => return Err(DriverError::AuthFailed.into()),
    }
    let now = driver.attributes();
    let colored = now.mode == Some(Mode::Color);
    let state = LightState {
        power,
        brightness: now.brightness,
        temperature: now.temperature.filter(|_| !colored),
        color: now.color.filter(|_| colored),
        mode: now.mode,
    };
    if state == LightState::default() {
        return Err(DriverError::NotConfirmed.into());
    }
    save(&app, "the scene could not be saved", move |app| {
        if let Some(store) = &app.store {
            store.save_scene(&state)?;
        }
        *app.scene.write().unwrap() = Some(state);
        Ok(())
    })
    .await?;
    Ok(Json(custom_scene(state)))
}

impl From<TimerError> for Failure {
    fn from(error: TimerError) -> Self {
        let (status, code, message) = match error {
            TimerError::NotFound => (
                StatusCode::NOT_FOUND,
                ErrorCode::TimerNotFound,
                "no timer has this id",
            ),
            TimerError::UnknownLight => (
                StatusCode::NOT_FOUND,
                ErrorCode::LightNotFound,
                "no light has this id",
            ),
            TimerError::TooMany => (
                StatusCode::BAD_REQUEST,
                ErrorCode::TooManyTimers,
                "there are too many timers",
            ),
            TimerError::Storage(error) => {
                warn!("cannot save: {error}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ErrorCode::Internal,
                    "the timer could not be saved",
                )
            }
        };
        Self(status, code, message)
    }
}

fn timer_id(id: Result<Path<u64>, PathRejection>) -> Result<u64, Failure> {
    id.map(|Path(id)| id)
        .map_err(|_| bad_request("invalid timer id"))
}

fn timer_spec(body: Result<Json<TimerSpec>, JsonRejection>) -> Result<TimerSpec, Failure> {
    let Json(spec) = body.map_err(|_| bad_request("expected a JSON object with a timer"))?;
    match spec.problem() {
        Some(problem) => Err(bad_request(problem)),
        None => Ok(spec),
    }
}

async fn list_timers(State(app): Shared) -> Json<Vec<Timer>> {
    Json(app.timers.list())
}

async fn add_timer(
    State(app): Shared,
    body: Result<Json<TimerSpec>, JsonRejection>,
) -> Result<Json<Timer>, Failure> {
    let spec = timer_spec(body)?;
    Ok(Json(app.timers.put(None, spec).await?))
}

async fn set_timer(
    State(app): Shared,
    id: Result<Path<u64>, PathRejection>,
    body: Result<Json<TimerSpec>, JsonRejection>,
) -> Result<Json<Timer>, Failure> {
    let id = timer_id(id)?;
    let spec = timer_spec(body)?;
    Ok(Json(app.timers.put(Some(id), spec).await?))
}

async fn delete_timer(
    State(app): Shared,
    id: Result<Path<u64>, PathRejection>,
) -> Result<Json<Vec<Timer>>, Failure> {
    let id = timer_id(id)?;
    Ok(Json(app.timers.delete(id).await?))
}

fn session_id(id: Result<Path<u64>, PathRejection>) -> Result<u64, Failure> {
    id.map(|Path(id)| id)
        .map_err(|_| bad_request("invalid session id"))
}

fn no_session() -> Failure {
    Failure(
        StatusCode::NOT_FOUND,
        ErrorCode::SyncNotFound,
        "no sync session has this id",
    )
}

async fn start_sync(State(app): Shared) -> Result<Json<SyncSession>, Failure> {
    let timed = |index| app.timers.drives(index);
    Ok(Json(app.sync.start(timed).await.ok_or(Failure(
        StatusCode::BAD_REQUEST,
        ErrorCode::Unsupported,
        "no connected light can show colour",
    ))?))
}

/// Answers at once: it never waits for a bulb.
async fn sync_frame(
    State(app): Shared,
    id: Result<Path<u64>, PathRejection>,
    body: Result<Json<SyncFrame>, JsonRejection>,
) -> Result<StatusCode, Failure> {
    let id = session_id(id)?;
    let invalid = || bad_request("expected a JSON object with a colour frame");
    let Json(frame) = body.map_err(|_| invalid())?;
    let color = frame.color().ok_or_else(invalid)?;
    if !app.sync.frame(id, frame.seq, color) {
        return Err(no_session());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn stop_sync(
    State(app): Shared,
    id: Result<Path<u64>, PathRejection>,
) -> Result<StatusCode, Failure> {
    if !app.sync.stop(session_id(id)?).await {
        return Err(no_session());
    }
    Ok(StatusCode::NO_CONTENT)
}
