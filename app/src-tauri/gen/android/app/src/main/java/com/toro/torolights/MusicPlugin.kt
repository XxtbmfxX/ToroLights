package com.toro.torolights

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.activity.result.ActivityResult
import androidx.core.content.ContextCompat
import app.tauri.PermissionState
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class StartArgs {
  var generation: Int = 0
}

/** Called from Rust only: the interface has no permission for this plugin. */
@TauriPlugin(
  permissions = [
    Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = "audio"),
    Permission(strings = ["android.permission.POST_NOTIFICATIONS"], alias = "notifications"),
  ]
)
class MusicPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun notificationAccess(invoke: Invoke) {
    invoke.resolve(JSObject().put("granted", MediaReader.hasAccess(activity)))
  }

  @Command
  fun openNotificationAccess(invoke: Invoke) {
    try {
      activity.startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
      invoke.resolve(JSObject())
    } catch (error: Exception) {
      invoke.reject("the settings could not be opened")
    }
  }

  @Command
  fun start(invoke: Invoke) {
    // Playback capture exists since Android 10; album art alone works before that
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return artOnly(invoke, "capture_unsupported")
    // Without the notification permission the capture still works
    val wanted = mutableListOf("audio")
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) wanted.add("notifications")
    if (wanted.all { getPermissionState(it) == PermissionState.GRANTED }) return consent(invoke)
    requestPermissionForAliases(wanted.toTypedArray(), invoke, "permitted")
  }

  @PermissionCallback
  fun permitted(invoke: Invoke) {
    if (getPermissionState("audio") != PermissionState.GRANTED) {
      return artOnly(invoke, "capture_denied")
    }
    consent(invoke)
  }

  private fun consent(invoke: Invoke) {
    val manager =
      activity.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
    // A single app would limit the audio to that app: ask for the whole screen
    val intent =
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
      } else {
        manager.createScreenCaptureIntent()
      }
    startActivityForResult(invoke, intent, "consented")
  }

  @ActivityCallback
  fun consented(invoke: Invoke, result: ActivityResult) {
    val data = result.data
    if (result.resultCode != Activity.RESULT_OK || data == null) {
      return artOnly(invoke, "capture_denied")
    }
    val service = Intent(activity, CaptureService::class.java)
      .putExtra(CaptureService.CODE, result.resultCode)
      .putExtra(CaptureService.CONSENT, data)
    run(invoke, service)
  }

  /** Without audio capture the album art can still give the colours. */
  private fun artOnly(invoke: Invoke, refusal: String) {
    if (!MediaReader.hasAccess(activity)) return refuse(invoke, refusal)
    run(invoke, Intent(activity, CaptureService::class.java))
  }

  private fun run(invoke: Invoke, service: Intent) {
    try {
      val generation = invoke.parseArgs(StartArgs::class.java).generation
      ContextCompat.startForegroundService(
        activity, service.putExtra(CaptureService.GENERATION, generation),
      )
      invoke.resolve(JSObject())
    } catch (error: Exception) {
      Log.w("ToroLights", "audio capture could not start", error)
      refuse(invoke, "capture_unavailable")
    }
  }

  private fun refuse(invoke: Invoke, code: String) {
    invoke.resolve(JSObject().put("refused", code))
  }
}
