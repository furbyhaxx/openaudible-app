package dev.rune.app_open_audible

import android.content.Context
import android.os.Handler
import android.os.Looper
import dev.hobel.HobelCredentials
import dev.hobel.HobelMediaService
import org.json.JSONArray
import org.json.JSONObject

internal fun Context.trustedMediaCaller(uid: Int): Boolean {
    if (uid == applicationInfo.uid || uid == android.os.Process.SYSTEM_UID) return true
    return checkPermission(android.Manifest.permission.MEDIA_CONTENT_CONTROL, -1, uid) ==
        android.content.pm.PackageManager.PERMISSION_GRANTED
}

internal data class AutoBrowseEntry(
    val mediaId: String,
    val title: String,
    val subtitle: String?,
    val description: String?,
    val browsable: Boolean,
    val playable: Boolean,
    val coverBookId: String?,
    val downloadStatus: Long,
    val playbackStatus: Int,
    val completionPct: Double?,
    val groupTitle: String?,
)

internal data class AutoErrorState(
    val code: String,
    val message: String,
    val resolution: String,
    val resolutionLabel: String?,
)

internal data class AutoQueueItemState(
    val queueId: Long,
    val mediaId: String,
    val title: String,
    val subtitle: String,
    val coverBookId: String?,
)

internal data class AutoSessionState(
    val attached: Boolean,
    val hobelSessionActive: Boolean,
    val hasSources: Boolean,
    val online: Boolean,
    val bookId: String?,
    val title: String,
    val artist: String,
    val album: String,
    val durationMs: Long,
    val hasCover: Boolean,
    val playing: Boolean,
    val loading: Boolean,
    val positionMs: Long,
    val rate: Float,
    val skipBackSecs: Int,
    val skipFwdSecs: Int,
    val skipBackLabel: String,
    val skipFwdLabel: String,
    val rateLabel: String,
    val bookmarkLabel: String,
    val error: AutoErrorState?,
    val queueTitle: String,
    val queue: List<AutoQueueItemState>,
    val activeQueueId: Long,
)

internal object AutoMediaBridge {
    const val CMD_PLAY = 0
    const val CMD_PAUSE = 1
    const val CMD_TOGGLE_PLAY_PAUSE = 2
    const val CMD_STOP = 3
    const val CMD_NEXT_CHAPTER = 4
    const val CMD_PREV_CHAPTER = 5
    const val CMD_SEEK_TO_MS = 6
    const val CMD_SEEK_BY_SECS = 7
    const val CMD_PLAY_FROM_MEDIA_ID = 8
    const val CMD_PREPARE_FROM_MEDIA_ID = 9
    const val CMD_PLAY_FROM_SEARCH = 10
    const val CMD_PREPARE_FROM_SEARCH = 11
    const val CMD_SKIP_TO_QUEUE_ITEM = 12
    const val CMD_SET_PLAYBACK_SPEED = 13
    const val CMD_CUSTOM_ACTION = 14
    const val CMD_CLIENT_CONNECTED = 15

    private val loadLock = Any()
    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile private var loaded = false
    @Volatile private var listener: ((Boolean, Boolean) -> Unit)? = null

    fun ensureLoaded(context: Context) {
        if (loaded) return
        synchronized(loadLock) {
            if (loaded) return
            val app = context.applicationContext
            HobelCredentials.attach(app)
            HobelMediaService.attach(app)
            System.loadLibrary("open_audible")
            val downloadsDir = app.getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)?.absolutePath
            val locales = app.resources.configuration.locales.toLanguageTags()
            nativeInitContext(
                app.filesDir.absolutePath,
                app.cacheDir.absolutePath,
                app.noBackupFilesDir?.absolutePath,
                downloadsDir,
                locales,
            )
            loaded = true
        }
    }

    fun setListener(cb: ((Boolean, Boolean) -> Unit)?) {
        listener = cb
    }

    fun sessionState(): AutoSessionState? {
        val raw = try {
            nativeSessionJson()
        } catch (_: UnsatisfiedLinkError) {
            return null
        }
        return parseSession(raw)
    }

    fun browseChildren(parentId: String): List<AutoBrowseEntry> {
        val raw = try {
            nativeBrowseChildrenJson(parentId)
        } catch (_: UnsatisfiedLinkError) {
            return emptyList()
        }
        return parseBrowseList(raw)
    }

    fun search(query: String): List<AutoBrowseEntry> {
        val raw = try {
            nativeSearchJson(query)
        } catch (_: UnsatisfiedLinkError) {
            return emptyList()
        }
        return parseBrowseList(raw)
    }

    fun coverBytes(bookId: String): ByteArray? {
        return try {
            nativeCoverBytes(bookId)
        } catch (_: UnsatisfiedLinkError) {
            null
        }
    }

    fun sendCommand(kind: Int, arg: String? = null, value: Double = 0.0) {
        try {
            nativeCommand(kind, arg, value)
        } catch (_: UnsatisfiedLinkError) {
            // Native library not yet loaded.
        }
    }

    @JvmStatic
    fun onSessionChanged(catalogChanged: Boolean, playbackChanged: Boolean) {
        val cb = listener ?: return
        mainHandler.post { cb(catalogChanged, playbackChanged) }
    }

    private fun parseBrowseList(raw: String): List<AutoBrowseEntry> {
        val arr = try {
            JSONArray(raw)
        } catch (_: RuntimeException) {
            return emptyList()
        }
        val out = ArrayList<AutoBrowseEntry>(arr.length())
        for (i in 0 until arr.length()) {
            val obj = arr.optJSONObject(i) ?: continue
            val mediaId = obj.optString("media_id", "")
            val title = obj.optString("title", "")
            if (mediaId.isEmpty() || title.isEmpty()) continue
            out.add(
                AutoBrowseEntry(
                    mediaId = mediaId,
                    title = title,
                    subtitle = obj.optNullableString("subtitle"),
                    description = obj.optNullableString("description"),
                    browsable = obj.optBoolean("browsable", false),
                    playable = obj.optBoolean("playable", false),
                    coverBookId = obj.optNullableString("cover_book_id"),
                    downloadStatus = obj.optLong("download_status", 0L),
                    playbackStatus = obj.optInt("playback_status", 0),
                    completionPct = if (obj.isNull("completion_pct")) null else obj.optDouble("completion_pct"),
                    groupTitle = obj.optNullableString("group_title"),
                ),
            )
        }
        return out
    }

    private fun parseSession(raw: String): AutoSessionState? {
        val obj = try {
            JSONObject(raw)
        } catch (_: RuntimeException) {
            return null
        }
        val errObj = obj.optJSONObject("error")
        val error = errObj?.let {
            AutoErrorState(
                code = it.optString("code", "app_error"),
                message = it.optString("message", ""),
                resolution = it.optString("resolution", "none"),
                resolutionLabel = it.optNullableString("resolution_label"),
            )
        }
        val queueArr = obj.optJSONArray("queue")
        val queue = ArrayList<AutoQueueItemState>(queueArr?.length() ?: 0)
        if (queueArr != null) {
            for (i in 0 until queueArr.length()) {
                val item = queueArr.optJSONObject(i) ?: continue
                queue.add(
                    AutoQueueItemState(
                        queueId = item.optLong("queue_id", -1L),
                        mediaId = item.optString("media_id", ""),
                        title = item.optString("title", ""),
                        subtitle = item.optString("subtitle", ""),
                        coverBookId = item.optNullableString("cover_book_id"),
                    ),
                )
            }
        }
        return AutoSessionState(
            attached = obj.optBoolean("attached", false),
            hobelSessionActive = obj.optBoolean("hobel_session_active", false),
            hasSources = obj.optBoolean("has_sources", false),
            online = obj.optBoolean("online", true),
            bookId = obj.optNullableString("book_id"),
            title = obj.optString("title", ""),
            artist = obj.optString("artist", ""),
            album = obj.optString("album", ""),
            durationMs = obj.optLong("duration_ms", -1L),
            hasCover = obj.optBoolean("has_cover", false),
            playing = obj.optBoolean("playing", false),
            loading = obj.optBoolean("loading", false),
            positionMs = obj.optLong("position_ms", 0L),
            rate = obj.optDouble("rate", 1.0).toFloat(),
            skipBackSecs = obj.optInt("skip_back_secs", 15),
            skipFwdSecs = obj.optInt("skip_fwd_secs", 30),
            skipBackLabel = obj.optString("skip_back_label", "-15s"),
            skipFwdLabel = obj.optString("skip_fwd_label", "+30s"),
            rateLabel = obj.optString("rate_label", "1.0×"),
            bookmarkLabel = obj.optString("bookmark_label", "Save clip"),
            error = error,
            queueTitle = obj.optString("queue_title", ""),
            queue = queue,
            activeQueueId = obj.optLong("active_queue_id", -1L),
        )
    }

    private fun JSONObject.optNullableString(key: String): String? {
        if (isNull(key)) return null
        val value = optString(key, "")
        return value.ifEmpty { null }
    }

    @JvmStatic
    private external fun nativeInitContext(
        filesDir: String,
        cacheDir: String,
        noBackupFilesDir: String?,
        downloadsDir: String?,
        languageTags: String,
    )

    @JvmStatic
    private external fun nativeSessionJson(): String

    @JvmStatic
    private external fun nativeBrowseChildrenJson(parentId: String): String

    @JvmStatic
    private external fun nativeSearchJson(query: String): String

    @JvmStatic
    private external fun nativeCoverBytes(bookId: String): ByteArray?

    @JvmStatic
    private external fun nativeCommand(kind: Int, arg: String?, value: Double)
}
