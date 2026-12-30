mod client;
mod connection;
mod error;
mod music;
#[cfg(target_os = "android")]
mod scanner;

use std::{path::PathBuf, sync::Mutex};

use connection::Connection;
use error::AppError;
use serde::Serialize;
use tauri::{Manager, State};
use torolights_common::{Light, LightState, Power, Scene, Timer, TimerSpec};

struct App {
    client: reqwest::Client,
    dir: PathBuf,
    connection: Mutex<Option<Connection>>,
}

impl App {
    fn set(&self, connection: Option<Connection>) {
        *self.connection.lock().unwrap_or_else(|e| e.into_inner()) = connection;
    }

    fn get(&self) -> Option<Connection> {
        self.connection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn require(&self) -> Result<Connection, AppError> {
        self.get()
            .ok_or_else(|| AppError::new("not_configured", "no server configured"))
    }
}

/// The interface only ever learns the address, never the token.
#[derive(Serialize)]
struct ConnectionView {
    address: String,
}

fn storage(error: std::io::Error) -> AppError {
    AppError::new("storage", &error.to_string())
}

#[tauri::command]
fn get_connection(app: State<'_, App>) -> Option<ConnectionView> {
    app.get().map(|c| ConnectionView { address: c.address })
}

#[tauri::command]
async fn save_connection(
    app: State<'_, App>,
    address: String,
    token: String,
) -> Result<(), AppError> {
    connect(&app, Connection::new(&address, &token)?).await
}

/// Saves a connection only once the server has accepted it.
async fn connect(app: &App, connection: Connection) -> Result<(), AppError> {
    client::list_lights(&app.client, &connection).await?;
    connection.save(&app.dir).map_err(storage)?;
    app.set(Some(connection));
    Ok(())
}

/// False when the user closes the scanner.
#[cfg(target_os = "android")]
#[tauri::command]
async fn scan_connection(
    app: State<'_, App>,
    scanner: State<'_, scanner::Scanner<tauri::Wry>>,
) -> Result<bool, AppError> {
    let Some(code) = scanner.scan().await? else {
        return Ok(false);
    };
    connect(&app, Connection::from_pairing(&code)?).await?;
    Ok(true)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn scan_connection() -> Result<bool, AppError> {
    Err(AppError::new(
        "scanner_unavailable",
        "only the Android app can scan",
    ))
}

#[tauri::command]
fn forget_connection(app: State<'_, App>) -> Result<(), AppError> {
    Connection::delete(&app.dir).map_err(storage)?;
    app.set(None);
    Ok(())
}

#[tauri::command]
async fn list_lights(app: State<'_, App>) -> Result<Vec<Light>, AppError> {
    client::list_lights(&app.client, &app.require()?).await
}

#[tauri::command]
async fn set_power(app: State<'_, App>, id: String, power: Power) -> Result<Light, AppError> {
    client::set_power(&app.client, &app.require()?, &id, power).await
}

#[tauri::command]
async fn rename_light(app: State<'_, App>, id: String, name: String) -> Result<Light, AppError> {
    client::rename_light(&app.client, &app.require()?, &id, &name).await
}

#[tauri::command]
async fn set_state(app: State<'_, App>, id: String, change: LightState) -> Result<Light, AppError> {
    client::set_state(&app.client, &app.require()?, &id, change).await
}

#[tauri::command]
async fn list_scenes(app: State<'_, App>) -> Result<Vec<Scene>, AppError> {
    client::list_scenes(&app.client, &app.require()?).await
}

#[tauri::command]
async fn save_scene(app: State<'_, App>, light: String) -> Result<Scene, AppError> {
    client::save_scene(&app.client, &app.require()?, &light).await
}

#[tauri::command]
async fn list_timers(app: State<'_, App>) -> Result<Vec<Timer>, AppError> {
    client::list_timers(&app.client, &app.require()?).await
}

#[tauri::command]
async fn create_timer(app: State<'_, App>, spec: TimerSpec) -> Result<Timer, AppError> {
    client::create_timer(&app.client, &app.require()?, &spec).await
}

#[tauri::command]
async fn update_timer(app: State<'_, App>, id: u64, spec: TimerSpec) -> Result<Timer, AppError> {
    client::update_timer(&app.client, &app.require()?, id, &spec).await
}

#[tauri::command]
async fn delete_timer(app: State<'_, App>, id: u64) -> Result<Vec<Timer>, AppError> {
    client::delete_timer(&app.client, &app.require()?, id).await
}

/// Sends the colours of what this device is playing until stopped.
#[tauri::command]
async fn start_music(
    handle: tauri::AppHandle,
    app: State<'_, App>,
    music: State<'_, music::Music>,
) -> Result<(), AppError> {
    music
        .start(&handle, app.client.clone(), app.require()?)
        .await
}

#[tauri::command]
async fn stop_music(music: State<'_, music::Music>) -> Result<(), AppError> {
    music.stop().await;
    Ok(())
}

#[tauri::command]
fn music_status(music: State<'_, music::Music>) -> music::Status {
    music.status()
}

/// Android only: whether album art can be read. `None` where it does not apply.
#[tauri::command]
async fn notification_access(handle: tauri::AppHandle) -> Result<Option<bool>, AppError> {
    #[cfg(target_os = "android")]
    return handle
        .state::<music::android::Player<tauri::Wry>>()
        .notification_access()
        .await
        .map(Some);
    #[cfg(not(target_os = "android"))]
    {
        let _ = handle;
        Ok(None)
    }
}

#[tauri::command]
async fn open_notification_access(handle: tauri::AppHandle) -> Result<(), AppError> {
    #[cfg(target_os = "android")]
    handle
        .state::<music::android::Player<tauri::Wry>>()
        .open_notification_access()
        .await?;
    #[cfg(not(target_os = "android"))]
    let _ = handle;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "android")]
    let builder = builder
        .plugin(scanner::init())
        .plugin(music::android::init());
    builder
        .setup(|tauri| {
            let dir = tauri.path().app_local_data_dir()?;
            // An unreadable file must not lock the user out: ask for the connection again.
            let connection = Connection::load(&dir).unwrap_or_default();
            tauri.manage(music::Music::default());
            tauri.manage(App {
                client: client::build()?,
                dir,
                connection: Mutex::new(connection),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_connection,
            save_connection,
            scan_connection,
            forget_connection,
            list_lights,
            set_power,
            rename_light,
            set_state,
            list_scenes,
            save_scene,
            list_timers,
            create_timer,
            update_timer,
            delete_timer,
            start_music,
            stop_music,
            music_status,
            notification_access,
            open_notification_access
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
