package dev.rune.app_open_audible

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import java.io.FileNotFoundException
import java.io.IOException
import java.util.concurrent.Executors

/**
 * Read-only [ContentProvider] serving cached audiobook cover art to Android Auto.
 */
class AutoArtworkProvider : ContentProvider() {

    private val pipeExecutor = Executors.newCachedThreadPool { runnable ->
        Thread(runnable, "oa-auto-art").apply { isDaemon = true }
    }

    override fun onCreate(): Boolean = true

    override fun getType(uri: Uri): String? {
        val bookId = parseBookId(uri) ?: return null
        val ctx = context ?: return null
        if (!ctx.trustedMediaCaller(android.os.Binder.getCallingUid())) return null
        AutoMediaBridge.ensureLoaded(ctx)
        val bytes = AutoMediaBridge.coverBytes(bookId) ?: return null
        return sniffMime(bytes)
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor? {
        if (mode != "r") {
            throw SecurityException("AutoArtworkProvider is read-only")
        }
        val bookId = parseBookId(uri) ?: throw FileNotFoundException("Missing cover id")
        val ctx = context ?: throw FileNotFoundException("Unavailable context")
        if (!ctx.trustedMediaCaller(android.os.Binder.getCallingUid())) throw SecurityException("Untrusted media client")
        AutoMediaBridge.ensureLoaded(ctx)
        val bytes = AutoMediaBridge.coverBytes(bookId) ?: throw FileNotFoundException("Cover not found")

        val pipe = ParcelFileDescriptor.createPipe()
        val readSide = pipe[0]
        val writeSide = pipe[1]
        pipeExecutor.execute {
            try {
                ParcelFileDescriptor.AutoCloseOutputStream(writeSide).use { out ->
                    out.write(bytes)
                    out.flush()
                }
            } catch (_: IOException) {
                try {
                    writeSide.close()
                } catch (_: IOException) {
                    // Ignore close error after pipe failure.
                }
            }
        }
        return readSide
    }

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor? = null

    override fun insert(uri: Uri, values: ContentValues?): Uri? {
        throw UnsupportedOperationException("AutoArtworkProvider is read-only")
    }

    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int {
        throw UnsupportedOperationException("AutoArtworkProvider is read-only")
    }

    override fun update(
        uri: Uri,
        values: ContentValues?,
        selection: String?,
        selectionArgs: Array<out String>?,
    ): Int {
        throw UnsupportedOperationException("AutoArtworkProvider is read-only")
    }

    private fun parseBookId(uri: Uri): String? {
        val segments = uri.pathSegments ?: return null
        if (segments.size != 2 || segments[0] != "cover") return null
        val id = segments[1]
        return id.takeIf { it.isNotEmpty() }
    }

    private fun sniffMime(bytes: ByteArray): String {
        return when {
            bytes.size >= 8 &&
                bytes[0] == 0x89.toByte() &&
                bytes[1] == 'P'.code.toByte() &&
                bytes[2] == 'N'.code.toByte() &&
                bytes[3] == 'G'.code.toByte() -> "image/png"
            bytes.size >= 12 &&
                bytes[0] == 'R'.code.toByte() &&
                bytes[1] == 'I'.code.toByte() &&
                bytes[2] == 'F'.code.toByte() &&
                bytes[3] == 'F'.code.toByte() -> "image/webp"
            else -> "image/jpeg"
        }
    }
}
