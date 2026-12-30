package com.toro.torolights

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import kotlin.concurrent.thread
import kotlin.math.PI
import kotlin.math.exp
import kotlin.math.sqrt

/**
 * Captures what the phone plays and hands only band levels to Rust, plus what the media session
 * says is playing. Without the capture consent it only does the latter. No sample is stored.
 * The bands match `Analyzer` in the common crate.
 */
class CaptureService : Service() {
  private var projection: MediaProjection? = null
  private var wakeLock: PowerManager.WakeLock? = null
  @Volatile private var generation = 0
  @Volatile private var worker: Thread? = null

  private val stopped = object : MediaProjection.Callback() {
    // The user or the system ended it, for instance by locking the screen on recent Android
    override fun onStop() = stopSelf()
  }

  private external fun levels(generation: Int, bass: Float, mid: Float, treble: Float): Boolean

  private external fun media(generation: Int, now: Long, info: String, art: IntArray)

  private external fun ended(generation: Int)

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    release()
    if (intent == null) {
      stopSelf()
      return START_NOT_STICKY
    }
    generation = intent.getIntExtra(GENERATION, 0)
    try {
      run(intent)
    } catch (error: Exception) {
      Log.w("ToroLights", "audio capture failed", error)
      stopSelf()
    }
    return START_NOT_STICKY
  }

  @SuppressLint("WakelockTimeout")
  private fun run(intent: Intent) {
    val consented = intent.hasExtra(CONSENT) && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
    // Android 14 requires the foreground service, of the right type, before the projection
    ServiceCompat.startForeground(
      this, NOTIFICATION, notification(),
      when {
        consented -> ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q ->
          ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        else -> 0
      },
    )
    val record = if (consented) capture(intent) else null
    wakeLock = (getSystemService(Context.POWER_SERVICE) as PowerManager)
      .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "torolights:music")
      .apply { acquire() }
    record?.startRecording()
    val current = generation
    worker = thread(name = "torolights-music") { work(record, current) }
  }

  // RECORD_AUDIO was granted before the consent that leads here
  @SuppressLint("MissingPermission")
  @RequiresApi(Build.VERSION_CODES.Q)
  private fun capture(intent: Intent): AudioRecord {
    val consent: Intent =
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        intent.getParcelableExtra(CONSENT, Intent::class.java)
      } else {
        @Suppress("DEPRECATION") intent.getParcelableExtra(CONSENT)
      } ?: error("no consent")
    val manager = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
    val projection = manager.getMediaProjection(intent.getIntExtra(CODE, 0), consent)
      ?: error("no projection")
    this.projection = projection
    projection.registerCallback(stopped, Handler(Looper.getMainLooper()))

    val config = AudioPlaybackCaptureConfiguration.Builder(projection)
      .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
      .addMatchingUsage(AudioAttributes.USAGE_GAME)
      .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
      .build()
    val format = AudioFormat.Builder()
      .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
      .setSampleRate(RATE)
      .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
      .build()
    val smallest = AudioRecord.getMinBufferSize(
      RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT,
    )
    return AudioRecord.Builder()
      .setAudioFormat(format)
      .setBufferSizeInBytes(maxOf(smallest, WINDOW * 4))
      .setAudioPlaybackCaptureConfig(config)
      .build()
  }

  /** Every 50 milliseconds the levels, and twice a second what is playing. */
  private fun work(record: AudioRecord?, current: Int) {
    val reader = MediaReader(this)
    val analyzer = Analyzer()
    val samples = ShortArray(WINDOW)
    var nextPoll = 0L
    try {
      while (worker === Thread.currentThread()) {
        val now = SystemClock.elapsedRealtime()
        if (now >= nextPoll) {
          nextPoll = now + POLL_MILLIS
          val playing = reader.read()
          media(current, now, playing.info, playing.art)
        }
        val wanted = if (record == null) {
          Thread.sleep(50)
          levels(current, 0f, 0f, 0f)
        } else {
          // Playback capture delivers zeros while nothing plays, so this keeps returning
          val read = record.read(samples, 0, samples.size)
          if (read <= 0) break
          val (bass, mid, treble) = analyzer.levels(samples, read)
          levels(current, bass, mid, treble)
        }
        if (!wanted) break
      }
    } finally {
      record?.release()
      // Still the current worker: it ended by itself, or Rust no longer wants it
      if (worker === Thread.currentThread()) stopSelf()
    }
  }

  private class Analyzer {
    private val lowWeight = weight(250.0)
    private val highWeight = weight(4_000.0)
    private var low = 0f
    private var high = 0f

    private fun weight(cutoff: Double) = (1 - exp(-2 * PI * cutoff / RATE)).toFloat()

    fun levels(samples: ShortArray, count: Int): Triple<Float, Float, Float> {
      var bass = 0f
      var mid = 0f
      var treble = 0f
      for (i in 0 until count) {
        val sample = samples[i] / 32_768f
        low += (sample - low) * lowWeight
        high += (sample - high) * highWeight
        bass += low * low
        mid += (high - low) * (high - low)
        treble += (sample - high) * (sample - high)
      }
      return Triple(sqrt(bass / count), sqrt(mid / count), sqrt(treble / count))
    }
  }

  private fun release() {
    worker = null
    // Unregistered first: a late callback must not stop the next capture
    projection?.unregisterCallback(stopped)
    projection?.stop()
    projection = null
    wakeLock?.let { if (it.isHeld) it.release() }
    wakeLock = null
  }

  override fun onTaskRemoved(rootIntent: Intent?) = stopSelf()

  override fun onDestroy() {
    release()
    ended(generation)
    super.onDestroy()
  }

  private fun notification(): Notification {
    val notifications = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      notifications.createNotificationChannel(
        NotificationChannel(CHANNEL, "Música", NotificationManager.IMPORTANCE_LOW),
      )
    }
    val open = PendingIntent.getActivity(
      this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
    )
    return NotificationCompat.Builder(this, CHANNEL)
      .setSmallIcon(android.R.drawable.ic_media_play)
      .setContentTitle("ToroLights: luces con música")
      .setContentText("Las luces siguen lo que suena. Toque para abrir y detener.")
      .setContentIntent(open)
      .setOngoing(true)
      .build()
  }

  companion object {
    const val GENERATION = "generation"
    const val CODE = "code"
    const val CONSENT = "consent"
    private const val CHANNEL = "music"
    private const val NOTIFICATION = 1
    private const val RATE = 44_100
    private const val POLL_MILLIS = 500L
    /** 50 milliseconds. */
    private const val WINDOW = RATE / 20
  }
}
