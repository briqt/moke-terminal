package com.briqt.moke.sync

import android.content.ClipData
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.system.ErrnoException
import android.system.OsConstants
import androidx.core.content.FileProvider
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext

internal const val BACKUP_MIME = "application/octet-stream"
private const val LIMIT = 32 * 1024 * 1024

internal suspend fun readBackup(context: Context, uri: Uri): SyncOutcome<ByteArray> = runInterruptible(Dispatchers.IO) {
    try {
        require(uri.scheme == ContentResolver.SCHEME_CONTENT)
        checkNotNull(context.contentResolver.openInputStream(uri)).use(::readBackupBytes)
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        SyncOutcome.Failed(SyncError.ReadFile)
    }
}

/** The provider need not advertise a size, and its estimate is not an upper bound. */
internal fun readBackupBytes(input: InputStream): SyncOutcome<ByteArray> {
    val out = ByteArrayOutputStream()
    val buf = ByteArray(DEFAULT_BUFFER_SIZE)
    while (true) {
        val n = input.read(buf, 0, minOf(buf.size, LIMIT - out.size() + 1))
        if (n == -1) return SyncOutcome.Ok(out.toByteArray())
        if (n <= 0) return SyncOutcome.Failed(SyncError.ReadFile)
        if (n > LIMIT - out.size()) return SyncOutcome.Failed(SyncError.TooLarge)
        out.write(buf, 0, n)
    }
}

internal enum class SaveBackup { SAVED, FULL, FAILED }

internal suspend fun saveBackup(context: Context, uri: Uri, backup: EncryptedBackup) = withContext(Dispatchers.IO) {
    writeBackup(backup) {
        require(uri.scheme == ContentResolver.SCHEME_CONTENT)
        context.contentResolver.openOutputStream(uri, "wt")
    }
}

/** A failed close is a failed save. A provider can return an old document, so never delete it on failure. */
internal fun writeBackup(backup: EncryptedBackup, open: () -> OutputStream?): SaveBackup = try {
    checkNotNull(open()).use { it.write(backup.bytes) }
    SaveBackup.SAVED
} catch (e: CancellationException) {
    throw e
} catch (e: Exception) {
    if (generateSequence<Throwable>(e) { it.cause }.any { it is ErrnoException && it.errno == OsConstants.ENOSPC }) {
        SaveBackup.FULL
    } else SaveBackup.FAILED
}

/** Share only the ciphertext we wrote, never the selected provider's potentially changed document. */
internal object BackupShares {
    private var started = false

    @Synchronized fun start(context: Context) {
        if (!started) clear(context)
    }

    @Synchronized fun clear(context: Context) {
        started = true
        // A removed or unavailable cache must not prevent a new backup.
        runCatching { File(context.cacheDir, "shared_backup").deleteRecursively() }
    }

    @Synchronized fun send(context: Context, backup: EncryptedBackup): Intent {
        start(context)
        val dir = File(context.cacheDir, "shared_backup/${UUID.randomUUID()}")
        require(backup.name == File(backup.name).name && backup.name.endsWith(BackupName.EXTENSION))
        val file = File(dir, backup.name)
        check(dir.mkdirs())
        try {
            file.writeBytes(backup.bytes)
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
            return Intent(Intent.ACTION_SEND).apply {
                type = BACKUP_MIME
                putExtra(Intent.EXTRA_STREAM, uri)
                clipData = ClipData.newRawUri(null, uri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
        } catch (e: Exception) {
            dir.deleteRecursively()
            throw e
        }
    }
}
