//! "Audio del teléfono": `MusicPlugin.kt` asks for consent and starts `CaptureService.kt`, which
//! reports band levels straight to Rust, without passing through the interface or the main
//! thread, so it keeps working in the background.

use std::ffi::c_void;

use jni::{
    JNIEnv,
    objects::{JIntArray, JObject, JString},
};
use serde::{Deserialize, Serialize};
use tauri::{
    Manager, Runtime,
    plugin::{Builder, PluginHandle, TauriPlugin},
};
use torolights_common::music::Bands;

use crate::error::AppError;

pub struct Player<R: Runtime>(PluginHandle<R>);

#[derive(Serialize)]
struct Start {
    generation: u32,
}

#[derive(Deserialize)]
struct Started {
    /// Absent when capture started.
    refused: Option<String>,
}

impl<R: Runtime> Player<R> {
    pub async fn start(&self, generation: u32) -> Result<(), AppError> {
        let failed = |message: &str| AppError::new("capture_unavailable", message);
        let started = self
            .0
            .run_mobile_plugin_async::<Started>("start", Start { generation })
            .await
            .map_err(|e| failed(&e.to_string()))?;
        match started.refused {
            Some(code) => Err(AppError::new(&code, "capture was not allowed")),
            None => Ok(()),
        }
    }
}

#[derive(Deserialize)]
struct Access {
    granted: bool,
}

impl<R: Runtime> Player<R> {
    /// Whether the user let the app see what is playing.
    pub async fn notification_access(&self) -> Result<bool, AppError> {
        self.ask("notificationAccess")
            .await
            .map(|a: Access| a.granted)
    }

    pub async fn open_notification_access(&self) -> Result<(), AppError> {
        self.ask::<serde_json::Value>("openNotificationAccess")
            .await
            .map(drop)
    }

    async fn ask<T: serde::de::DeserializeOwned>(&self, command: &str) -> Result<T, AppError> {
        self.0
            .run_mobile_plugin_async(command, ())
            .await
            .map_err(|e| AppError::new("capture_unavailable", &e.to_string()))
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("music")
        .setup(|app, api| {
            let handle = api.register_android_plugin("com.toro.torolights", "MusicPlugin")?;
            app.manage(Player(handle));
            Ok(())
        })
        .build()
}

// JNI functions of `CaptureService`.

/// Returns 0 (false) when the service must stop.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_toro_torolights_CaptureService_levels(
    _env: *mut c_void,
    _service: *mut c_void,
    generation: i32,
    bass: f32,
    mid: f32,
    treble: f32,
) -> u8 {
    u8::from(super::heard(generation as u32, Bands { bass, mid, treble }))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_toro_torolights_CaptureService_ended(
    _env: *mut c_void,
    _service: *mut c_void,
    generation: i32,
) {
    super::ended(generation as u32);
}

/// `info` is the six lines `parse_info` reads; `art` is the album art as ARGB pixels, or empty.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_toro_torolights_CaptureService_media<'a>(
    mut env: JNIEnv<'a>,
    _service: JObject<'a>,
    generation: i32,
    now: i64,
    info: JString<'a>,
    art: JIntArray<'a>,
) {
    let Ok(info) = env.get_string(&info).map(String::from) else {
        return;
    };
    let pixels = || {
        let mut pixels = vec![0; env.get_array_length(&art).ok()?.try_into().ok()?];
        env.get_int_array_region(&art, 0, &mut pixels).ok()?;
        Some(pixels.into_iter().map(|p| p as u32).collect())
    };
    super::playing(generation as u32, &info, now.max(0) as u64, pixels);
}
