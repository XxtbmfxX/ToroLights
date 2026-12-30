//! QR scanning with Google's code scanner, through `ScannerPlugin.kt`. The result goes from
//! Kotlin to Rust without passing through the interface, and no camera permission is needed.

use serde::Deserialize;
use tauri::{
    Manager, Runtime,
    plugin::{Builder, PluginHandle, TauriPlugin},
};

use crate::error::AppError;

pub struct Scanner<R: Runtime>(PluginHandle<R>);

#[derive(Deserialize)]
struct Scan {
    /// Absent when the user closes the scanner.
    value: Option<String>,
}

impl<R: Runtime> Scanner<R> {
    pub async fn scan(&self) -> Result<Option<String>, AppError> {
        let scan = self.0.run_mobile_plugin_async::<Scan>("scan", ()).await;
        scan.map(|scan| scan.value)
            .map_err(|e| AppError::new("scanner_unavailable", &e.to_string()))
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("scanner")
        .setup(|app, api| {
            let handle = api.register_android_plugin("com.toro.torolights", "ScannerPlugin")?;
            app.manage(Scanner(handle));
            Ok(())
        })
        .build()
}
