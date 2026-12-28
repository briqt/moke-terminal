package com.briqt.moke.sync

import android.content.Context
import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = android.app.Application::class)
class BackupDocumentsTest {
    private val snapshot = EncryptedBackup("backup.mokesync", byteArrayOf(1, 2, 3))

    @Test fun limitDoesNotDependOnProviderMetadataAndAnUnconfirmedCloseIsNotASave() {
        val endless = object : InputStream() {
            var count = 0
            override fun read() = error("No single-byte reads")
            override fun read(b: ByteArray, off: Int, len: Int): Int {
                count += len
                check(count <= 32 * 1024 * 1024 + 1)
                return len
            }
        }
        assertEquals(SyncError.TooLarge, (readBackupBytes(endless) as SyncOutcome.Failed).error)
        val out = object : ByteArrayOutputStream() {
            override fun close() = throw IOException("Refused on close")
        }
        assertEquals(SaveBackup.FAILED, writeBackup(snapshot) { out })
        assertArrayEquals(snapshot.bytes, out.toByteArray())
    }

    @Test fun oldShareGrantsNeverReferToAnotherBackupWithTheSameName() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        try {
            val first = BackupShares.send(context, snapshot)
            assertEquals(Intent.FLAG_GRANT_READ_URI_PERMISSION, first.flags)
            val uri = first.clipData!!.getItemAt(0).uri
            val file = context.cacheDir.walkTopDown().single { it.name == snapshot.name }
            assertArrayEquals(snapshot.bytes, file.readBytes())
            BackupShares.clear(context)
            assertFalse(file.exists())
            assertNotEquals(uri, BackupShares.send(context, snapshot).clipData!!.getItemAt(0).uri)
        } finally {
            BackupShares.clear(context)
        }
    }
}
