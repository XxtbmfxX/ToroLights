package com.toro.torolights

import android.app.Activity
import android.util.Log
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning

/** Called from Rust only: the interface has no permission for this plugin. */
@TauriPlugin
class ScannerPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun scan(invoke: Invoke) {
    // Without this a failure here reaches the user as a generic message and nothing is logged
    try {
      start(invoke)
    } catch (error: Exception) {
      Log.w("ToroLights", "scanner could not start", error)
      invoke.reject(error.message ?: "the scanner could not start")
    }
  }

  private fun start(invoke: Invoke) {
    val options = GmsBarcodeScannerOptions.Builder()
      .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
      .enableAutoZoom()
      .build()
    GmsBarcodeScanning.getClient(activity, options)
      .startScan()
      .addOnSuccessListener { invoke.resolve(JSObject().put("value", it.rawValue)) }
      .addOnCanceledListener { invoke.resolve(JSObject()) }
      .addOnFailureListener {
        // The exception describes the scanner, never what was scanned
        Log.w("ToroLights", "scanner failed", it)
        invoke.reject(it.message ?: "the scanner failed")
      }
  }
}
