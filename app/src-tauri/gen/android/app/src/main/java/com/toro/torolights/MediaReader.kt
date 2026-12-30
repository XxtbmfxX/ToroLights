package com.toro.torolights

import android.content.ComponentName
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.net.Uri
import androidx.core.app.NotificationManagerCompat

/** What another app is playing and its album art. Nothing read here is ever logged. */
class MediaReader(private val context: Context) {
  /** Six lines for `parse_info` in Rust, and the art as ARGB pixels (empty if none). */
  class Snapshot(val info: String, val art: IntArray)

  private var uriKey = ""
  private var uriArt = IntArray(0)

  fun read(): Snapshot {
    if (!hasAccess(context)) return none("SIN_PERMISO")
    return try {
      val controller = playing() ?: return none("SIN_SESION")
      val metadata = controller.metadata
      val art = metadata?.let { artOf(it) } ?: IntArray(0)
      // 0 means no art
      val id = if (art.isEmpty()) 0 else art.contentHashCode() or 1
      val title =
        text(metadata, MediaMetadata.METADATA_KEY_TITLE, MediaMetadata.METADATA_KEY_DISPLAY_TITLE)
      val artist = text(
        metadata, MediaMetadata.METADATA_KEY_ARTIST,
        MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE,
      )
      Snapshot("OK\n${clean(controller.packageName)}\n$title\n$artist\n1\n$id", art)
    } catch (error: SecurityException) {
      none("SIN_PERMISO")
    } catch (error: Exception) {
      none("ERROR")
    }
  }

  private fun none(state: String) = Snapshot("$state\n\n\n\n0\n0", IntArray(0))

  /** The first active session of another app; Android lists them most important first. */
  private fun playing(): MediaController? {
    val manager = context.getSystemService(Context.MEDIA_SESSION_SERVICE) as MediaSessionManager
    val listener = ComponentName(context, MediaListenerService::class.java)
    return manager.getActiveSessions(listener)
      .firstOrNull { it.packageName != context.packageName && isActive(it.playbackState) }
  }

  // Like PlaybackState.isActive (API 31): buffering or changing songs also counts
  private fun isActive(state: PlaybackState?) = when (state?.state) {
    PlaybackState.STATE_PLAYING,
    PlaybackState.STATE_BUFFERING,
    PlaybackState.STATE_CONNECTING,
    PlaybackState.STATE_FAST_FORWARDING,
    PlaybackState.STATE_REWINDING,
    PlaybackState.STATE_SKIPPING_TO_NEXT,
    PlaybackState.STATE_SKIPPING_TO_PREVIOUS,
    PlaybackState.STATE_SKIPPING_TO_QUEUE_ITEM -> true
    else -> false
  }

  private fun text(metadata: MediaMetadata?, key: String, fallback: String): String {
    val value = metadata?.getText(key)?.takeIf { it.isNotEmpty() } ?: metadata?.getText(fallback)
    return clean(value)
  }

  private fun clean(value: CharSequence?) =
    value?.toString()?.replace('\n', ' ')?.replace('\r', ' ') ?: ""

  private fun artOf(metadata: MediaMetadata): IntArray? {
    for (key in listOf(
      MediaMetadata.METADATA_KEY_ALBUM_ART,
      MediaMetadata.METADATA_KEY_ART,
      MediaMetadata.METADATA_KEY_DISPLAY_ICON,
    )) {
      pixels(metadata.getBitmap(key))?.let { return it }
    }
    for (key in listOf(
      MediaMetadata.METADATA_KEY_ALBUM_ART_URI,
      MediaMetadata.METADATA_KEY_ART_URI,
      MediaMetadata.METADATA_KEY_DISPLAY_ICON_URI,
    )) {
      val uri = metadata.getString(key) ?: continue
      // Only what another app on the phone hands over, never the network
      if (!uri.startsWith("content://") && !uri.startsWith("android.resource://")) continue
      if (uri != uriKey) {
        uriArt = load(Uri.parse(uri)) ?: IntArray(0)
        uriKey = uri
      }
      return uriArt
    }
    return null
  }

  private fun pixels(bitmap: Bitmap?): IntArray? {
    if (bitmap == null || bitmap.isRecycled) return null
    // A bitmap that lives in the GPU cannot be read
    val readable =
      if (bitmap.config == Bitmap.Config.HARDWARE) {
        bitmap.copy(Bitmap.Config.ARGB_8888, false) ?: return null
      } else {
        bitmap
      }
    val out = IntArray(SIZE * SIZE)
    Bitmap.createScaledBitmap(readable, SIZE, SIZE, true)
      .getPixels(out, 0, SIZE, 0, 0, SIZE, SIZE)
    return out
  }

  // Decoded small, so a huge cover does not waste memory
  private fun load(uri: Uri): IntArray? = try {
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    decode(uri, options)
    options.inJustDecodeBounds = false
    options.inSampleSize = maxOf(1, minOf(options.outWidth, options.outHeight) / (2 * SIZE))
    pixels(decode(uri, options))
  } catch (error: Exception) {
    null
  }

  private fun decode(uri: Uri, options: BitmapFactory.Options): Bitmap? =
    context.contentResolver.openInputStream(uri).use {
      BitmapFactory.decodeStream(it, null, options)
    }

  companion object {
    private const val SIZE = 32

    fun hasAccess(context: Context) =
      context.packageName in NotificationManagerCompat.getEnabledListenerPackages(context)
  }
}
