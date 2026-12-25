package org.tunakvm.bridge

import android.content.*
import android.database.MatrixCursor
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import java.io.File
import java.util.UUID
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong

/** Only the system clipboard can grant a read capability for this exact image. */
class ClipboardImageProvider : ContentProvider() {
    override fun onCreate() = true
    override fun getType(uri: Uri) = "image/png"
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, args: Array<out String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<out String>?) = 0
    private fun image(uri: Uri): File {
        val name = uri.lastPathSegment ?: throw java.io.FileNotFoundException()
        if (!name.matches(Regex("[0-9a-f-]{36}[.]png"))) throw java.io.FileNotFoundException()
        return File(File(requireNotNull(context).cacheDir, "clipboard-images"), name)
    }
    override fun query(uri: Uri, projection: Array<out String>?, selection: String?,
                       args: Array<out String>?, sort: String?): MatrixCursor {
        val file = image(uri)
        val cols = projection ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        return MatrixCursor(cols).apply {
            if (file.exists()) addRow(cols.map { when (it) {
                OpenableColumns.DISPLAY_NAME -> "TunaKVM.png"
                OpenableColumns.SIZE -> file.length()
                else -> null
            } })
        }
    }
    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        require(mode == "r")
        return ParcelFileDescriptor.open(image(uri), ParcelFileDescriptor.MODE_READ_ONLY)
    }

    companion object {
        private val serial = AtomicLong()
        private val handler = Handler(Looper.getMainLooper())
        private val io = ThreadPoolExecutor(1, 1, 20, TimeUnit.SECONDS,
            ArrayBlockingQueue<Runnable>(1), ThreadPoolExecutor.DiscardOldestPolicy())
        fun deliver(ctx: Context, mime: String, bytes: ByteArray, current: () -> Boolean) {
            if (mime != "text/plain" && mime != "image/png") return
            val ticket = serial.incrementAndGet()
            val app = ctx.applicationContext
            io.execute {
                runCatching {
                    val dir = File(app.cacheDir, "clipboard-images")
                    val file = if (mime == "image/png") {
                        require(bytes.size in 24..16777216 && bytes.take(8).toByteArray()
                            .contentEquals(byteArrayOf(-119,80,78,71,13,10,26,10)))
                        dir.mkdirs()
                        File(dir, UUID.randomUUID().toString() + ".png").apply { writeBytes(bytes) }
                    } else null
                    val clip = if (file == null) ClipData.newPlainText("TunaKVM", bytes.toString(Charsets.UTF_8))
                    else ClipData("TunaKVM", arrayOf("image/png"), ClipData.Item(
                        Uri.Builder().scheme("content").authority(app.packageName + ".clip")
                            .appendPath(file.name).build()))
                    val previous = dir.listFiles()?.filter { it != file }.orEmpty()
                    handler.post {
                        if (ticket != serial.get() || !current()) { file?.delete(); return@post }
                        runCatching { app.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip) }
                            .onSuccess { previous.forEach { it.delete() } }
                            .onFailure { file?.delete(); android.util.Log.w("TunaClipboard", "publish failed", it) }
                    }
                }.onFailure { android.util.Log.w("TunaClipboard", "prepare failed", it) }
            }
        }
    }
}
