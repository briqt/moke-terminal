package com.briqt.moke.data

import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class SettingsSpacingTest : PreferencesStoreFixture() {
    private val line = floatPreferencesKey("line_spacing_mul")
    private val letter = floatPreferencesKey("letter_spacing_mul")

    @Test fun readingUsesTheDefaultOutsideTheRangeAndLeavesTheStoredValue(): Unit = runBlocking {
        val store = preferences("unrelated", "")
        val settings = SettingsStore(temporary.root, store)
        assertEquals(1.0f, settings.lineSpacing.first())
        assertEquals(1.0f, settings.letterSpacing.first())
        val cases = listOf(
            0.7f to 0.7f, 1.17f to 1.17f, 1.3f to 1.3f,
            0.69f to 1.0f, 1.31f to 1.0f, Float.NaN to 1.0f, Float.POSITIVE_INFINITY to 1.0f,
        )
        for ((stored, read) in cases) {
            store.edit { it[line] = stored; it[letter] = stored }
            assertEquals("line $stored", read, settings.lineSpacing.first())
            assertEquals("letter $stored", read, settings.letterSpacing.first())
            assertEquals(stored, store.data.first()[line])
            assertEquals(stored, store.data.first()[letter])
        }
    }

    @Test fun writingClampsToTheRange(): Unit = runBlocking {
        val store = preferences("unrelated", "")
        val settings = SettingsStore(temporary.root, store)
        settings.setLineSpacing(0.2f)
        settings.setLetterSpacing(2f)
        assertEquals(0.7f, store.data.first()[line])
        assertEquals(1.3f, store.data.first()[letter])
        settings.setLineSpacing(2f)
        settings.setLetterSpacing(0.2f)
        assertEquals(1.3f, store.data.first()[line])
        assertEquals(0.7f, store.data.first()[letter])
    }
}
