package dev.rune.app_open_audible

import android.app.PendingIntent
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaDescription
import android.media.MediaMetadata
import android.media.browse.MediaBrowser
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.service.media.MediaBrowserService
import java.util.Collections
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/**
 * Android Auto [MediaBrowserService] connected to OpenAudible's Rust session and catalog.
 */
class AutoMediaService : MediaBrowserService() {

    private val mainHandler = Handler(Looper.getMainLooper())
    private val worker: ExecutorService = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "oa-auto-browse").apply { isDaemon = true }
    }
    private val subscribedParents = Collections.synchronizedSet(LinkedHashSet<String>())

    private var mediaSession: MediaSession? = null
    private var lastSkipBackSecs = 15.0
    private var lastSkipFwdSecs = 30.0
    private var cachedArtBookId: String? = null
    private var cachedArtBitmap: Bitmap? = null

    override fun onCreate() {
        super.onCreate()
        AutoMediaBridge.ensureLoaded(applicationContext)

        val session = MediaSession(this, "OpenAudibleAuto")
        session.setCallback(SessionCallback())
        setSessionToken(session.sessionToken)
        mediaSession = session

        AutoMediaBridge.setListener { catalogChanged, playbackChanged ->
            syncFromBridge(catalogChanged, playbackChanged)
        }
        syncFromBridge(catalogChanged = false, playbackChanged = true)
    }

    override fun onGetRoot(
        clientPackageName: String,
        clientUid: Int,
        rootHints: Bundle?,
    ): BrowserRoot? {
        if (!trustedMediaCaller(clientUid)) return null
        AutoMediaBridge.ensureLoaded(applicationContext)
        AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_CLIENT_CONNECTED)

        val extras = Bundle().apply {
            putBoolean(EXTRA_SEARCH_SUPPORTED, true)
            putBoolean(EXTRA_CONTENT_STYLE_SUPPORTED, true)
            putInt(EXTRA_CONTENT_STYLE_BROWSABLE, CONTENT_STYLE_LIST)
            putInt(EXTRA_CONTENT_STYLE_PLAYABLE, CONTENT_STYLE_LIST)
        }
        return BrowserRoot(ROOT_ID, extras)
    }

    override fun onLoadChildren(
        parentId: String,
        result: Result<List<MediaBrowser.MediaItem>>,
    ) {
        synchronized(subscribedParents) {
            if (subscribedParents.size >= 64) {
                val first = subscribedParents.firstOrNull()
                if (first != null) subscribedParents.remove(first)
            }
            subscribedParents.add(parentId)
        }
        result.detach()
        worker.execute {
            val items = try {
                val entries = if (parentId.startsWith(SEARCH_PREFIX)) {
                    AutoMediaBridge.search(parentId.removePrefix(SEARCH_PREFIX))
                } else {
                    AutoMediaBridge.browseChildren(parentId)
                }
                entries.map(::toMediaItem)
            } catch (_: RuntimeException) {
                emptyList()
            }
            mainHandler.post {
                try {
                    result.sendResult(items)
                } catch (_: RuntimeException) {
                    // Client disconnected before result delivery.
                }
            }
        }
    }

    override fun onLoadItem(itemId: String, result: Result<MediaBrowser.MediaItem>) {
        result.detach()
        worker.execute {
            val item = try {
                AutoMediaBridge.browseChildren(TAB_LIBRARY)
                    .firstOrNull { it.mediaId == itemId }
                    ?.let(::toMediaItem)

            } catch (_: RuntimeException) {
                null
            }
            mainHandler.post {
                try {
                    result.sendResult(item)
                } catch (_: RuntimeException) {
                    // Client disconnected before result delivery.
                }
            }
        }
    }

    override fun onDestroy() {
        AutoMediaBridge.setListener(null)
        mediaSession?.let {
            it.isActive = false
            it.release()
        }
        mediaSession = null
        cachedArtBitmap = null
        cachedArtBookId = null
        worker.shutdownNow()
        super.onDestroy()
    }

    private fun syncFromBridge(catalogChanged: Boolean, playbackChanged: Boolean) {
        if (catalogChanged) {
            notifyChildrenChanged(ROOT_ID)
            val parents = synchronized(subscribedParents) { subscribedParents.toList() }
            for (parent in parents) {
                if (parent != ROOT_ID) {
                    notifyChildrenChanged(parent)
                }
            }
        }
        if (!playbackChanged) return
        val session = mediaSession ?: return
        val state = AutoMediaBridge.sessionState() ?: return

        lastSkipBackSecs = state.skipBackSecs.coerceAtLeast(1).toDouble()
        lastSkipFwdSecs = state.skipFwdSecs.coerceAtLeast(1).toDouble()

        val artUri = state.bookId?.takeIf { state.hasCover }?.let(::coverUri)
        val artBitmap = resolveActiveBitmap(state.bookId, state.hasCover)

        val metaBuilder = MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_MEDIA_ID, state.bookId?.let { "oa:book:$it" } ?: "")
            .putString(MediaMetadata.METADATA_KEY_TITLE, state.title)
            .putString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE, state.title)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, state.artist)
            .putString(MediaMetadata.METADATA_KEY_AUTHOR, state.artist)
            .putString(MediaMetadata.METADATA_KEY_ALBUM, state.album)
            .putString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE, state.album)
        if (state.durationMs >= 0L) {
            metaBuilder.putLong(MediaMetadata.METADATA_KEY_DURATION, state.durationMs)
        }
        if (artUri != null) {
            metaBuilder.putString(MediaMetadata.METADATA_KEY_ALBUM_ART_URI, artUri.toString())
            metaBuilder.putString(MediaMetadata.METADATA_KEY_DISPLAY_ICON_URI, artUri.toString())
        }
        if (artBitmap != null) {
            metaBuilder.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, artBitmap)
            metaBuilder.putBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON, artBitmap)
        }
        session.setMetadata(metaBuilder.build())

        if (state.queue.isNotEmpty()) {
            val queueItems = state.queue.map { entry ->
                val desc = MediaDescription.Builder()
                    .setMediaId(entry.mediaId)
                    .setTitle(entry.title)
                    .setSubtitle(entry.subtitle)
                    .apply {
                        entry.coverBookId?.let { setIconUri(coverUri(it)) }
                    }
                    .build()
                MediaSession.QueueItem(desc, entry.queueId)
            }
            session.setQueue(queueItems)
            session.setQueueTitle(state.queueTitle)
        } else {
            session.setQueue(null)
            session.setQueueTitle(null)
        }

        val pbState = when {
            state.error != null -> PlaybackState.STATE_ERROR
            state.loading -> PlaybackState.STATE_BUFFERING
            state.playing -> PlaybackState.STATE_PLAYING
            state.bookId != null -> PlaybackState.STATE_PAUSED
            else -> PlaybackState.STATE_NONE
        }
        val actions = PlaybackState.ACTION_PLAY or
            PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_PLAY_PAUSE or
            PlaybackState.ACTION_STOP or
            PlaybackState.ACTION_SEEK_TO or
            PlaybackState.ACTION_SKIP_TO_NEXT or
            PlaybackState.ACTION_SKIP_TO_PREVIOUS or
            PlaybackState.ACTION_REWIND or
            PlaybackState.ACTION_FAST_FORWARD or
            PlaybackState.ACTION_PLAY_FROM_MEDIA_ID or
            PlaybackState.ACTION_PREPARE_FROM_MEDIA_ID or
            PlaybackState.ACTION_PLAY_FROM_SEARCH or
            PlaybackState.ACTION_PREPARE_FROM_SEARCH or
            PlaybackState.ACTION_PREPARE or
            PlaybackState.ACTION_SKIP_TO_QUEUE_ITEM or
            PlaybackState.ACTION_SET_PLAYBACK_SPEED

        val pbBuilder = PlaybackState.Builder()
            .setActions(actions)
            .setState(
                pbState,
                state.positionMs.coerceAtLeast(0L),
                if (state.playing) state.rate else 0f,
            )
            .addCustomAction(
                ACTION_SKIP_BACK,
                state.skipBackLabel,
                resolveDrawable("ic_aa_replay", android.R.drawable.ic_media_rew),
            )
            .addCustomAction(
                ACTION_SKIP_FORWARD,
                state.skipFwdLabel,
                resolveDrawable("ic_aa_forward", android.R.drawable.ic_media_ff),
            )
            .addCustomAction(
                ACTION_CYCLE_RATE,
                state.rateLabel,
                resolveDrawable("ic_aa_speed", android.R.drawable.ic_menu_recent_history),
            )
            .addCustomAction(
                ACTION_BOOKMARK,
                state.bookmarkLabel,
                resolveDrawable("ic_aa_bookmark", android.R.drawable.ic_menu_save),
            )

        if (state.activeQueueId >= 0L) {
            pbBuilder.setActiveQueueItemId(state.activeQueueId)
        }

        val err = state.error
        if (err != null) {
            pbBuilder.setErrorMessage(err.message)
            if (err.resolution != "none" && !err.resolutionLabel.isNullOrEmpty()) {
                val launch = packageManager.getLaunchIntentForPackage(packageName)
                if (launch != null) {
                    launch.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                    val pending = PendingIntent.getActivity(
                        this,
                        101,
                        launch,
                        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                    )
                    val extras = Bundle().apply {
                        putString(EXTRA_ERROR_RESOLUTION_LABEL, err.resolutionLabel)
                        putParcelable(EXTRA_ERROR_RESOLUTION_INTENT, pending)
                    }
                    pbBuilder.setExtras(extras)
                }
            }
        }

        session.setPlaybackState(pbBuilder.build())
        // Keep HobelMediaService as the single active MediaSession when HobelView is hosting audio.
        session.isActive = !state.hobelSessionActive && state.playing
    }

    private fun resolveActiveBitmap(bookId: String?, hasCover: Boolean): Bitmap? {
        if (bookId == null || !hasCover) {
            cachedArtBookId = null
            cachedArtBitmap = null
            return null
        }
        if (cachedArtBookId == bookId && cachedArtBitmap != null) {
            return cachedArtBitmap
        }
        val bytes = AutoMediaBridge.coverBytes(bookId) ?: return null
        val decoded = decodeBoundedBitmap(bytes, MAX_ART_DIM)
        if (decoded != null) {
            cachedArtBookId = bookId
            cachedArtBitmap = decoded
        }
        return decoded
    }

    private fun decodeBoundedBitmap(bytes: ByteArray, maxDim: Int): Bitmap? {
        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            var sample = 1
            while (bounds.outWidth / sample > maxDim || bounds.outHeight / sample > maxDim) {
                sample *= 2
            }
            val opts = BitmapFactory.Options().apply { inSampleSize = sample }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts)
        } catch (_: RuntimeException) {
            null
        }
    }

    private fun toMediaItem(entry: AutoBrowseEntry): MediaBrowser.MediaItem {
        val extras = Bundle().apply {
            if (entry.playable) {
                putLong(EXTRA_DOWNLOAD_STATUS, entry.downloadStatus)
                putInt(EXTRA_PLAYBACK_STATUS, entry.playbackStatus)
                entry.completionPct?.let { pct ->
                    putDouble(EXTRA_COMPLETION_PERCENTAGE, pct.coerceIn(0.0, 1.0))
                }
            }
            entry.groupTitle?.let { putString(EXTRA_GROUP_TITLE, it) }
        }
        val descBuilder = MediaDescription.Builder()
            .setMediaId(entry.mediaId)
            .setTitle(entry.title)
            .setSubtitle(entry.subtitle)
            .setDescription(entry.description)
            .setExtras(extras)
        entry.coverBookId?.let { descBuilder.setIconUri(coverUri(it)) }

        var flags = 0
        if (entry.browsable) flags = flags or MediaBrowser.MediaItem.FLAG_BROWSABLE
        if (entry.playable) flags = flags or MediaBrowser.MediaItem.FLAG_PLAYABLE
        return MediaBrowser.MediaItem(descBuilder.build(), flags)
    }

    private fun coverUri(bookId: String): Uri {
        return Uri.Builder()
            .scheme("content")
            .authority("$packageName.auto.artwork")
            .appendPath("cover")
            .appendPath(bookId)
            .build()
    }

    private fun resolveDrawable(name: String, fallback: Int): Int {
        val id = resources.getIdentifier(name, "drawable", packageName)
        return if (id != 0) id else fallback
    }

    private inner class SessionCallback : MediaSession.Callback() {
        override fun onPrepare() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_CLIENT_CONNECTED)
        }

        override fun onPrepareFromMediaId(mediaId: String?, extras: Bundle?) {
            if (!mediaId.isNullOrEmpty()) {
                AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_PREPARE_FROM_MEDIA_ID, mediaId)
            }
        }

        override fun onPrepareFromSearch(query: String?, extras: Bundle?) {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_PREPARE_FROM_SEARCH, query.orEmpty())
        }

        override fun onPlay() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_PLAY)
        }

        override fun onPlayFromMediaId(mediaId: String?, extras: Bundle?) {
            if (!mediaId.isNullOrEmpty()) {
                AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_PLAY_FROM_MEDIA_ID, mediaId)
            }
        }

        override fun onPlayFromSearch(query: String?, extras: Bundle?) {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_PLAY_FROM_SEARCH, query.orEmpty())
        }

        override fun onPause() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_PAUSE)
        }

        override fun onStop() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_STOP)
        }

        override fun onSkipToNext() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_NEXT_CHAPTER)
        }

        override fun onSkipToPrevious() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_PREV_CHAPTER)
        }

        override fun onSeekTo(pos: Long) {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_SEEK_TO_MS, null, pos.toDouble())
        }

        override fun onRewind() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_SEEK_BY_SECS, null, -lastSkipBackSecs)
        }

        override fun onFastForward() {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_SEEK_BY_SECS, null, lastSkipFwdSecs)
        }

        override fun onSkipToQueueItem(id: Long) {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_SKIP_TO_QUEUE_ITEM, null, id.toDouble())
        }

        override fun onSetPlaybackSpeed(speed: Float) {
            AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_SET_PLAYBACK_SPEED, null, speed.toDouble())
        }

        override fun onCustomAction(action: String, extras: Bundle?) {
            if (action.isNotEmpty()) {
                AutoMediaBridge.sendCommand(AutoMediaBridge.CMD_CUSTOM_ACTION, action)
            }
        }
    }

    companion object {
        private const val ROOT_ID = "oa:root"
        private const val TAB_LIBRARY = "oa:tab:library"
        private const val SEARCH_PREFIX = "oa:search:"

        private const val ACTION_SKIP_BACK = "oa.action.skip_back"
        private const val ACTION_SKIP_FORWARD = "oa.action.skip_forward"
        private const val ACTION_CYCLE_RATE = "oa.action.cycle_rate"
        private const val ACTION_BOOKMARK = "oa.action.bookmark"

        private const val EXTRA_SEARCH_SUPPORTED = "android.media.browse.SEARCH_SUPPORTED"
        private const val EXTRA_CONTENT_STYLE_SUPPORTED = "android.media.browse.CONTENT_STYLE_SUPPORTED"
        private const val EXTRA_CONTENT_STYLE_BROWSABLE = "android.media.browse.CONTENT_STYLE_BROWSABLE_HINT"
        private const val EXTRA_CONTENT_STYLE_PLAYABLE = "android.media.browse.CONTENT_STYLE_PLAYABLE_HINT"
        private const val CONTENT_STYLE_LIST = 1

        private const val EXTRA_GROUP_TITLE = "android.media.browse.CONTENT_STYLE_GROUP_TITLE_HINT"
        private const val EXTRA_DOWNLOAD_STATUS = "android.media.extra.DOWNLOAD_STATUS"
        private const val EXTRA_PLAYBACK_STATUS = "android.media.extra.PLAYBACK_STATUS"
        private const val EXTRA_COMPLETION_PERCENTAGE = "androidx.media.MediaItem.Extras.COMPLETION_PERCENTAGE"
        private const val EXTRA_ERROR_RESOLUTION_LABEL = "android.media.extras.ERROR_RESOLUTION_ACTION_LABEL"
        private const val EXTRA_ERROR_RESOLUTION_INTENT = "android.media.extras.ERROR_RESOLUTION_ACTION_INTENT"

        private const val MAX_ART_DIM = 512
    }
}
