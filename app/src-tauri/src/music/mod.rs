//! Music sync, experimental. This device captures what it is playing, reduces it to band levels
//! and sends only colours. Audio is never stored or sent.

#[cfg(target_os = "android")]
pub mod android;
#[cfg(windows)]
mod windows;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::Serialize;
use tokio::sync::oneshot;
use tokio::time::{MissedTickBehavior, interval};
use torolights_common::art::NowPlaying;
use torolights_common::music::{Bands, ColorFrame, FRAME_MILLIS, Mapper, SyncFrame};

use crate::{client, connection::Connection, error::AppError};

/// Levels older than this count as silence: Windows delivers nothing while nothing plays.
const STALE: Duration = Duration::from_millis(250);
/// Failed frames in a row (several seconds) before giving up.
const MAX_FAILURES: u32 = 20;

static LEVELS: Mutex<Option<(Bands, Instant)>> = Mutex::new(None);
/// What the phone is playing. Always empty on other systems. Never logged.
static PLAYING: Mutex<Option<NowPlaying>> = Mutex::new(None);
/// Numbers each capture, so a late one cannot feed or end the next.
static GENERATION: AtomicU32 = AtomicU32::new(0);
static CAPTURING: AtomicBool = AtomicBool::new(false);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// From a capture. False tells it to stop.
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
fn heard(generation: u32, bands: Bands) -> bool {
    let current = generation == GENERATION.load(SeqCst);
    if current {
        *lock(&LEVELS) = Some((bands, Instant::now()));
    }
    current
}

/// The media session, from the Android service.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn playing(generation: u32, info: &str, now: u64, art: impl FnOnce() -> Option<Vec<u32>>) {
    if generation == GENERATION.load(SeqCst) {
        lock(&PLAYING).get_or_insert_default().update(
            &torolights_common::art::parse_info(info),
            now,
            art,
        );
    }
}

/// A capture that stopped by itself.
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
fn ended(generation: u32) {
    if generation == GENERATION.load(SeqCst) {
        CAPTURING.store(false, SeqCst);
    }
}

/// What the interface shows. No audio and no token.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    running: bool,
    /// The audio has been silent for a while.
    silent: bool,
    /// Something is playing whose art gives the colour.
    art: bool,
    levels: Bands,
    color: Option<ColorFrame>,
    /// Why it stopped by itself: `sync_ended`, `capture_ended` or an error code.
    ended: Option<String>,
}

struct Running {
    stop: oneshot::Sender<()>,
    task: tauri::async_runtime::JoinHandle<()>,
}

#[derive(Default)]
pub struct Music {
    running: tokio::sync::Mutex<Option<Running>>,
    status: Arc<Mutex<Status>>,
}

impl Music {
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    pub async fn start(
        &self,
        app: &tauri::AppHandle,
        client: Client,
        to: Connection,
    ) -> Result<(), AppError> {
        let mut running = self.running.lock().await;
        halt(running.take()).await;
        let generation = GENERATION.fetch_add(1, SeqCst) + 1;
        *lock(&LEVELS) = None;
        *lock(&PLAYING) = None;
        CAPTURING.store(true, SeqCst);
        // Capture first: without permission the lights must not change.
        let capture = start_capture(app, generation).await?;
        let session = client::start_sync(&client, &to).await;
        let session = match session {
            Ok(session) => session.session,
            Err(error) => {
                GENERATION.fetch_add(1, SeqCst);
                return Err(error);
            }
        };
        *lock(&self.status) = Status {
            running: true,
            ..Status::default()
        };
        let (stop, stopped) = oneshot::channel();
        let status = self.status.clone();
        let task = tauri::async_runtime::spawn(async move {
            // Windows stops capturing when this is dropped, with the task.
            let _capture = capture;
            let reason = stream(&client, &to, session, &status, stopped).await;
            GENERATION.fetch_add(1, SeqCst);
            if reason.as_deref() != Some("sync_ended") {
                // If this fails the server expires the session by itself.
                let _ = client::stop_sync(&client, &to, session).await;
            }
            *lock(&status) = Status {
                ended: reason,
                ..Status::default()
            };
        });
        *running = Some(Running { stop, task });
        Ok(())
    }

    pub async fn stop(&self) {
        halt(self.running.lock().await.take()).await;
    }
}

async fn halt(running: Option<Running>) {
    if let Some(Running { stop, task }) = running {
        let _ = stop.send(());
        let _ = task.await;
    }
}

/// Sends one colour per tick, one request at a time, so nothing piles up. Returns why it ended
/// by itself, or `None` if it was asked to stop.
async fn stream(
    client: &Client,
    to: &Connection,
    session: u64,
    status: &Mutex<Status>,
    mut stopped: oneshot::Receiver<()>,
) -> Option<String> {
    let mut mapper = Mapper::default();
    let mut every = interval(Duration::from_millis(FRAME_MILLIS));
    every.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut failures = 0;
    for seq in 0.. {
        tokio::select! {
            _ = &mut stopped => return None,
            _ = every.tick() => {}
        }
        if !CAPTURING.load(SeqCst) {
            return Some("capture_ended".into());
        }
        let bands = lock(&LEVELS)
            .filter(|(_, at)| at.elapsed() < STALE)
            .map(|(bands, _)| bands)
            .unwrap_or_default();
        let tint = lock(&PLAYING).as_ref().and_then(NowPlaying::tint);
        let step = mapper.step_tinted(bands, tint);
        *lock(status) = Status {
            running: true,
            silent: step.silent,
            art: tint.is_some(),
            levels: step.levels,
            color: Some(step.frame),
            ended: None,
        };
        let frame = SyncFrame {
            seq,
            hue: step.frame.hue,
            saturation: step.frame.saturation,
            brightness: step.frame.brightness,
        };
        match client::send_frame(client, to, session, frame).await {
            Ok(()) => failures = 0,
            Err(error) if error.code == "sync_not_found" => return Some("sync_ended".into()),
            Err(error) => {
                failures += 1;
                if failures >= MAX_FAILURES {
                    return Some(error.code);
                }
            }
        }
    }
    None
}

/// Stops capturing when dropped. Android stops by itself once its generation is old.
#[cfg(windows)]
type Capture = windows::Capture;
#[cfg(not(windows))]
type Capture = ();

#[cfg(windows)]
async fn start_capture(_: &tauri::AppHandle, generation: u32) -> Result<Capture, AppError> {
    windows::start(generation).await
}

#[cfg(target_os = "android")]
async fn start_capture(app: &tauri::AppHandle, generation: u32) -> Result<Capture, AppError> {
    use tauri::Manager;
    app.state::<android::Player<tauri::Wry>>()
        .start(generation)
        .await
}

#[cfg(not(any(windows, target_os = "android")))]
async fn start_capture(_: &tauri::AppHandle, _: u32) -> Result<Capture, AppError> {
    Err(AppError::new(
        "capture_unavailable",
        "only the Windows and Android apps can capture audio",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn streams_colours_until_the_server_ends_the_session() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = Connection::new(&listener.local_addr().unwrap().to_string(), "s3cret").unwrap();
        let seen = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut chunk = [0; 2048];
            let n = socket.read(&mut chunk).await.unwrap();
            let body = r#"{"code":"sync_not_found","message":"m"}"#;
            let reply = format!(
                "HTTP/1.1 404 X\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&chunk[..n]).into_owned()
        });
        CAPTURING.store(true, SeqCst);
        let status = Mutex::default();
        let (_stop, stopped) = oneshot::channel();
        let reason = stream(&client::build().unwrap(), &to, 7, &status, stopped).await;
        assert_eq!(reason.as_deref(), Some("sync_ended"));
        let seen = seen.await.unwrap();
        assert!(seen.starts_with("PUT /api/sync/7 HTTP/1.1"), "{seen}");
        assert!(lock(&status).color.is_some());
    }
}
