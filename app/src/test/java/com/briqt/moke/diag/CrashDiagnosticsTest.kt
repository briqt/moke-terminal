package com.briqt.moke.diag

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.nio.file.Files
import kotlin.concurrent.thread
import kotlin.time.Duration.Companion.seconds
import kotlin.time.measureTime

class CrashDiagnosticsTest {

    @Test
    fun `sanitizer strips private keys, URLs, credentials, IPs, addresses, and user paths while preserving stack readability`() {
        val raw = buildString {
            appendLine("java.io.IOException: failed connecting ssh://alice:hunter2@prod.example.com:2222 from 198.51.100.42:54321 and [2001:db8::1]:22 or fe80::1a2b:3c4d")
            appendLine("Auth failed for root@ops.internal.example with password=\"MySecret!99\" token=ghp_1234567890abcdef Authorization: Bearer abc.def.ghi")
            appendLine("Key file /data/user/0/com.briqt.moke/files/keys/id_ed25519 and /home/alice/.ssh/id_rsa and /storage/emulated/0/Download/prod.pem")
            appendLine("-----BEGIN OPENSSH PRIVATE KEY-----")
            appendLine("b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW")
            appendLine("-----END OPENSSH PRIVATE KEY-----")
            appendLine("Native lib /data/app/~~abc/com.briqt.moke-1/lib/arm64/libmoke_core.so and /data/user/0/com.briqt.moke/lib/libmoke_core.so")
            appendLine("Object ref com.briqt.moke.ui.MokeViewModel@1a2b3c4 at 12:34:56 on v0.2.6-rc.4")
        }

        val clean = CrashSanitizer.sanitize(raw)

        // 敏感信息全部被清除
        assertFalse(clean.contains("hunter2"))
        assertFalse(clean.contains("prod.example.com"))
        assertFalse(clean.contains("198.51.100.42"))
        assertFalse(clean.contains("2001:db8::1"))
        assertFalse(clean.contains("fe80::1a2b:3c4d"))
        assertFalse(clean.contains("ops.internal.example"))
        assertFalse(clean.contains("MySecret!99"))
        assertFalse(clean.contains("ghp_1234567890abcdef"))
        assertFalse(clean.contains("abc.def.ghi"))
        assertFalse(clean.contains("b3BlbnNzaC1rZXktdjE"))
        assertFalse(clean.contains("/home/alice"))
        assertFalse(clean.contains("/storage/emulated/0/Download/prod.pem"))
        assertFalse(clean.contains("files/keys/id_ed25519"))

        // 诊断可读信息得以保留
        assertTrue(clean.contains("<REDACTED_PEM>"))
        assertTrue(clean.contains("<REDACTED_URL>"))
        assertTrue(clean.contains("<REDACTED_IP>"))
        assertTrue(clean.contains("<REDACTED_SECRET>"))
        assertTrue(clean.contains("<REDACTED_ADDR>"))
        assertTrue(clean.contains("<REDACTED_PATH>/libmoke_core.so"))
        assertTrue(clean.contains("<APP_DIR>/lib/arm64/libmoke_core.so"))
        assertTrue(clean.contains("com.briqt.moke.ui.MokeViewModel@1a2b3c4"))
        assertTrue(clean.contains("12:34:56"))
        assertTrue(clean.contains("v0.2.6-rc.4"))
    }

    @Test
    fun `sanitizer covers IPv6 prose, MagicDNS, contextual hosts, JSON secrets, cookies, Mosh, PuTTY, and BiDi chars`() {
        val raw = buildString {
            appendLine("dial tcp fe80::1a2b:3c4d: connection refused and host:2001:db8::1 failed")
            appendLine("https://[2001:db8::1]:8443/webdav/secret.mokesync and content://com.android.externalstorage/docs/id_rsa")
            appendLine("{\"password\": \"JsonSecret!\", \"auth_key\": \"tskey-auth-k1234567890\"}")
            appendLine("Cookie: session=abc; csrf=xyz")
            appendLine("MOSH CONNECT 60001 AAAAAAAAAAAAAAAAAAAAAA")
            appendLine("UnknownHostException: Unable to resolve host \"db.prod.corp.example\" via mynode.tail12345.ts.net:443 and bastion.corp.example:2222")
            appendLine("Path /data/user_de/0/com.briqt.moke/secret and /root/.ssh/id_ed25519 and C:\\Users\\alice\\key.ppk")
            appendLine("bidi \u202Espoof\u0085ctrl")
            appendLine("Keep java frame: at com.briqt.moke.ui.MokeViewModel.init(MokeViewModel.kt:120)")
            appendLine("PuTTY-User-Key-File-2: ssh-rsa\nEncryption: none\nPrivate-Lines: 1\nAAAASECRET")
        }

        val clean = CrashSanitizer.sanitize(raw)

        assertFalse(clean.contains("fe80::1a2b:3c4d"))
        assertFalse(clean.contains("2001:db8::1"))
        assertFalse(clean.contains("secret.mokesync"))
        assertFalse(clean.contains("externalstorage"))
        assertFalse(clean.contains("JsonSecret!"))
        assertFalse(clean.contains("tskey-auth-"))
        assertFalse(clean.contains("csrf=xyz"))
        assertFalse(clean.contains("AAAAAAAAAAAAAAAAAAAAAA"))
        assertFalse(clean.contains("db.prod.corp.example"))
        assertFalse(clean.contains("tail12345.ts.net"))
        assertFalse(clean.contains("bastion.corp.example"))
        assertFalse(clean.contains("/root/.ssh"))
        assertFalse(clean.contains("Users\\alice"))
        assertFalse(clean.contains("AAAASECRET"))
        assertFalse(clean.contains("\u202E"))
        assertFalse(clean.contains("\u0085"))
        // 代码包名与 Kotlin 源码行号保留
        assertTrue(clean.contains("com.briqt.moke.ui.MokeViewModel.init(MokeViewModel.kt:120)"))
    }

    // 线性实现处理每项输入只需毫秒级；灾难性回溯在 64 KiB 上慢出数量级：单个二次回溯模式即需十秒上下，
    // 指数回溯不会结束。逐项计时给慢机留出余量，整例超时限制等待时间。
    @Test(timeout = 30_000)
    fun `sanitizer is immune to ReDoS on 64 KiB adversarial inputs`() {
        val inputs = mapOf(
            "advPem" to "-----BEGIN ".repeat(4000) + "A".repeat(20_000),
            "advUnclosedPem" to "-----BEGIN A-----".repeat(3800),
            "advIpv6" to "[::%".repeat(8000),
            "advDots" to "a.".repeat(32_000) + "x",
            "advHostSpaces" to "host" + " ".repeat(60_000) + "!",
        )
        for ((name, input) in inputs) {
            val elapsed = measureTime { CrashSanitizer.sanitize(input, maxChars = 32 * 1024) }
            assertTrue("Sanitizer took ${elapsed.inWholeMilliseconds}ms on $name", elapsed < 5.seconds)
        }
    }

    @Test
    fun `toGitHubIssueUrl targets bug_report yml and re-sanitizes untrusted fields`() {
        val report = CrashReport(
            appVersion = "0.2.6-rc.5",
            versionCode = 86,
            buildType = "release",
            osVersion = "16",
            androidSdk = 36,
            deviceModel = "Model host 198.51.100.7",
            abi = "arm64-v8a",
            kind = CrashKind.UNCAUGHT,
            createdAt = "2026-12-08T04:00:00Z",
            timestampMs = 1_765_166_400_000L,
            fingerprint = "0123456789abcdef",
            summary = "Failed ssh://alice:pass123@secret.internal.example:22",
            breadcrumbs = listOf("AppCreate", "INJECTED_BAD", "Terminal"),
            stackTrace = "token=ghp_secret999 at root@prod.internal.example",
        )
        val url = report.toGitHubIssueUrl()
        assertTrue(url.contains("template=bug_report.yml"))
        assertTrue(url.contains("what-happened="))
        assertTrue(url.contains("version="))
        assertTrue(url.contains("device="))
        assertTrue(url.contains("steps="))
        assertTrue(url.contains("logs="))
        assertFalse(url.contains("INJECTED_BAD"))
        assertFalse(url.contains("pass123"))
        assertFalse(url.contains("secret.internal.example"))
        assertFalse(url.contains("ghp_secret999"))
        assertFalse(url.contains("198.51.100.7"))
    }

    @Test
    fun `fingerprint ignores line numbers and memory offsets for stable aggregation`() {
        val stack1 = """
            java.lang.NullPointerException: Parameter b is null
                at com.briqt.moke.update.UpdateChecker.isNewer(UpdateChecker.kt:7)
                at com.briqt.moke.ui.MokeViewModel.updateInfo(MokeViewModel.kt:245)
                at com.briqt.moke.MainActivity.onCreate(MainActivity.kt:135)
        """.trimIndent()
        val stack2 = """
            java.lang.NullPointerException: Parameter b is null
                at com.briqt.moke.update.UpdateChecker.isNewer(UpdateChecker.kt:118)
                at com.briqt.moke.ui.MokeViewModel.updateInfo(MokeViewModel.kt:252)
                at com.briqt.moke.MainActivity.onCreate(MainActivity.kt:140)
        """.trimIndent()
        val stackOther = """
            java.lang.IllegalStateException: Other
                at com.briqt.moke.terminal.KernelSshTransport.open(KernelSshTransport.kt:42)
        """.trimIndent()

        val fp1 = CrashSanitizer.computeFingerprint(CrashKind.UNCAUGHT, "java.lang.NullPointerException", stack1)
        val fp2 = CrashSanitizer.computeFingerprint(CrashKind.UNCAUGHT, "java.lang.NullPointerException", stack2)
        val fpOther = CrashSanitizer.computeFingerprint(CrashKind.UNCAUGHT, "java.lang.IllegalStateException", stackOther)

        assertEquals(16, fp1.length)
        assertEquals(fp1, fp2)
        assertNotEquals(fp1, fpOther)
    }

    @Test
    fun `report JSON enforces 48 KiB ceiling and strips local-only metadata`() {
        val hugeStack = buildString {
            repeat(2000) { i ->
                appendLine("    at com.briqt.moke.ui.Sample.step$i(Sample.kt:$i) 非常长的调试帧信息")
            }
        }
        val report = CrashReport(
            appVersion = "0.2.6-rc.5",
            versionCode = 86,
            buildType = "release",
            osVersion = "16 (API 36)",
            androidSdk = 36,
            deviceModel = "TestDevice",
            abi = "arm64-v8a",
            kind = CrashKind.UNCAUGHT,
            createdAt = "2026-12-08T04:00:00Z",
            timestampMs = 1_765_166_400_000L,
            fingerprint = "0123456789abcdef",
            summary = "Boom",
            breadcrumbs = listOf("Home:Connections", "INJECTED_SECRET_HOST", "Terminal"),
            stackTrace = hugeStack,
            prompted = true,
        )

        val shown = report.toJson(pretty = false)
        assertTrue(
            "Report JSON exceeded 48 KiB: ${shown.toByteArray(Charsets.UTF_8).size}",
            shown.toByteArray(Charsets.UTF_8).size <= CrashReport.MAX_BYTES,
        )
        val parsed = JSONObject(shown)
        assertFalse(parsed.has("_prompted"))
        assertFalse(parsed.has("_timestampMs"))
        val crumbs = parsed.getJSONArray("breadcrumbs")
        assertEquals(2, crumbs.length())
        assertEquals("Home:Connections", crumbs.getString(0))
        assertEquals("Terminal", crumbs.getString(1))

        val restored = CrashReport.fromDiskJson(report.toDiskJson())
        assertNotNull(restored)
        assertEquals(true, restored!!.prompted)
        assertEquals(report.timestampMs, restored.timestampMs)
    }

    @Test
    fun `storage enforces 5-item ring buffer, preserves exit cursor on clear, and deduplicates uncaught exits`() {
        val dir = Files.createTempDirectory("moke-crash-storage-test").toFile()
        try {
            val storage = CrashStorage(dir)
            storage.writeExitCursor(9_000L)
            for (i in 1..7) {
                storage.save(
                    CrashReport(
                        reportId = "rep$i",
                        appVersion = "0.2.6-rc.5",
                        versionCode = 86,
                        buildType = "debug",
                        osVersion = "16",
                        androidSdk = 36,
                        deviceModel = "Test",
                        abi = "arm64-v8a",
                        kind = CrashKind.UNCAUGHT,
                        createdAt = CrashReport.formatUtcIso(i * 10_000L),
                        timestampMs = i * 10_000L,
                        fingerprint = "fp$i",
                        summary = "Crash $i",
                        breadcrumbs = emptyList(),
                        stackTrace = "trace $i",
                    ),
                )
            }
            val list = storage.list()
            assertEquals(CrashStorage.MAX_REPORTS, list.size)
            assertEquals(listOf("rep7", "rep6", "rep5", "rep4", "rep3"), list.map { it.reportId })

            assertTrue(storage.hasRecentUncaughtNear(70_500L, windowMs = 5_000L))
            assertFalse(storage.hasRecentUncaughtNear(90_000L, windowMs = 5_000L))

            storage.markPrompted("rep7")
            assertTrue(storage.get("rep7")!!.prompted)

            storage.clearAll()
            assertTrue(storage.list().isEmpty())
            assertEquals(9_000L, storage.readExitCursor())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `loop guard trips on 3rd crash within 10s and resets after cooldown or explicit reset`() {
        val dir = Files.createTempDirectory("moke-loop-guard-test").toFile()
        try {
            val guard = CrashLoopGuard(dir)
            assertTrue(guard.recordCrashAndShouldShowUi(1_000L))
            assertTrue(guard.recordCrashAndShouldShowUi(4_000L))
            assertFalse(guard.recordCrashAndShouldShowUi(8_000L))
            // 超过 10s 冷却窗口后恢复展示
            assertTrue(guard.recordCrashAndShouldShowUi(25_000L))
            assertTrue(guard.recordCrashAndShouldShowUi(26_000L))
            // 稳定运行后 reset 清零计数
            guard.reset()
            assertTrue(guard.recordCrashAndShouldShowUi(27_000L))
            assertTrue(guard.recordCrashAndShouldShowUi(28_000L))
            assertFalse(guard.recordCrashAndShouldShowUi(29_000L))
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `tombstone parser decodes realistic multi-MB high-ASCII AOSP protobuf tombstones and plain text fallback`() {
        // 构造真实 AOSP tombstone 布局：高 ASCII 头部（build_fingerprint/timestamp/selinux_label >94% 可打印）、
        // 135 个干扰线程（含大体积 registers/memory_dump 总计 >600 KiB），目标 crashingTid 排在最后。
        val protoBytes = buildRealisticAospTombstoneProto(
            tid = 9001,
            signalName = "SIGSEGV",
            codeName = "SEGV_MAPERR",
            abortMessage = "Fatal signal in native test",
            threadName = "moke-worker",
            noiseThreadCount = 135,
            frames = listOf(
                Triple(0x12340L, "moke_ffi_test", "/data/app/pkg/lib/arm64/libmoke_core.so"),
                Triple(0x56780L, "uniffi_entry", "/data/app/pkg/lib/arm64/libjnidispatch.so"),
            ),
        )
        assertTrue("Expected realistic tombstone > 600 KiB", protoBytes.size > 600 * 1024)
        val parsed = TombstoneParser.parseBytes(protoBytes)
        assertNotNull(parsed)
        assertEquals("SIGSEGV", parsed!!.signalName)
        assertEquals("SEGV_MAPERR", parsed.signalCodeName)
        assertEquals("Fatal signal in native test", parsed.abortMessage)
        assertEquals("moke-worker", parsed.threadName)
        assertEquals(2, parsed.frames.size)
        assertTrue(parsed.frames[0].contains("libmoke_core.so"))
        assertTrue(parsed.frames[0].contains("moke_ffi_test"))
        assertTrue(parsed.toSummary().contains("SIGSEGV (SEGV_MAPERR)"))

        // 若 crashingTid 在 threads map 中缺失，绝不张冠李戴拿无关线程冒充
        val missingTidProto = buildRealisticAospTombstoneProto(
            tid = 7777,
            signalName = "SIGABRT",
            codeName = "SI_TKILL",
            abortMessage = "missing thread test",
            threadName = "other-thread",
            noiseThreadCount = 3,
            includeCrashingThread = false,
            frames = listOf(Triple(0x1111L, "other_fn", "/system/lib64/libc.so")),
        )
        val parsedMissing = TombstoneParser.parseBytes(missingTidProto)
        assertNotNull(parsedMissing)
        assertEquals("SIGABRT", parsedMissing!!.signalName)
        assertTrue(parsedMissing.frames.isEmpty())

        // 无信号/无帧的纯垃圾文本（含以 0x72 'r' 开头触发 abort_message 标签字节的文本）均返回 null
        assertNull(TombstoneParser.parseBytes("hello world random non-tombstone text".toByteArray()))
        assertNull(TombstoneParser.parseBytes("r random ascii starting with proto tag 0x72".toByteArray()))

        // 真实纯文本 tombstone 开头含 Build fingerprint: 'generic/...'（第 88 字节踩中 0x72），必须正确降级纯文本解析
        val plain = """
            *** *** *** *** *** *** *** *** *** *** *** *** *** *** *** ***
            Build fingerprint: 'generic/aosp_arm64/aosp_arm64:14/UP1A/12345:user/release-keys'
            signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault addr 0x0
            Abort message: 'unit test abort'
            backtrace:
              #00 pc 000000000004a1b0 /data/app/x/lib/arm64/libmoke_core.so (rust_fn+16)
        """.trimIndent()
        val parsedPlain = TombstoneParser.parseBytes(plain.toByteArray(Charsets.UTF_8))
        assertNotNull(parsedPlain)
        assertTrue(parsedPlain!!.signalName.contains("SIGSEGV"))
        assertEquals(1, parsedPlain.frames.size)
    }

    @Test
    fun `breadcrumbs enforce whitelist and 128-byte process state summary cap`() {
        val raw = List(30) { if (it % 2 == 0) Breadcrumb.TERMINAL.id else Breadcrumb.HOME_SETTINGS.id } +
            listOf("user-host.example.com", "secret-path")
        val encoded = CrashBreadcrumbs.encodeProcessStateSummary(raw)
        assertTrue(encoded.size <= 128)
        val decoded = CrashBreadcrumbs.decodeProcessStateSummary(encoded)
        assertTrue(decoded.isNotEmpty())
        assertTrue(decoded.all { it in CrashSanitizer.ALLOWED_BREADCRUMBS })
        assertFalse("user-host.example.com" in decoded)
    }

    private fun buildRealisticAospTombstoneProto(
        tid: Int,
        signalName: String,
        codeName: String,
        abortMessage: String,
        threadName: String,
        noiseThreadCount: Int,
        includeCrashingThread: Boolean = true,
        frames: List<Triple<Long, String, String>>,
    ): ByteArray {
        val signalBytes = pbMessage {
            writeVarintField(1, 11)
            writeStringField(2, signalName)
            writeStringField(4, codeName)
        }
        val dummyMemDump = ByteArray(8 * 1024) { 0x41 }
        val crashThreadBytes = pbMessage {
            writeVarintField(1, tid.toLong())
            writeStringField(2, threadName)
            writeBytesField(5, dummyMemDump)
            for ((pc, fn, file) in frames) {
                val frameBytes = pbMessage {
                    writeVarintField(1, pc)
                    writeStringField(4, fn)
                    writeStringField(6, file)
                }
                writeBytesField(4, frameBytes)
            }
        }
        val crashMapEntry = pbMessage {
            writeVarintField(1, tid.toLong())
            writeBytesField(2, crashThreadBytes)
        }
        return pbMessage {
            // 真实 AOSP 开头字段（95%+ 可打印 ASCII）
            writeVarintField(1, 0) // arch
            writeStringField(2, "generic/aosp_arm64/aosp_arm64:16/BP2A.250605.031/12345678:user/release-keys")
            writeStringField(4, "2026-12-08 04:00:00.123456789+0000")
            writeVarintField(5, 4200) // pid
            writeVarintField(6, tid.toLong()) // crashing tid
            writeVarintField(7, 10234) // uid
            writeStringField(8, "u:r:untrusted_app:s0:c234,c256,c512,c768")
            writeStringField(9, "com.briqt.moke")
            writeBytesField(10, signalBytes)
            writeStringField(14, abortMessage)
            // 先写 noiseThreadCount 个带 4.5 KiB memory_dump 的干扰线程，总大小 > 600 KiB
            for (i in 1..noiseThreadCount) {
                val noiseThread = pbMessage {
                    writeVarintField(1, i.toLong())
                    writeStringField(2, "Binder:$i")
                    writeBytesField(5, dummyMemDump)
                    writeBytesField(4, pbMessage {
                        writeVarintField(1, 0x9999L)
                        writeStringField(4, "binder_loop")
                        writeStringField(6, "/system/lib64/libbinder.so")
                    })
                }
                writeBytesField(16, pbMessage {
                    writeVarintField(1, i.toLong())
                    writeBytesField(2, noiseThread)
                })
            }
            if (includeCrashingThread) {
                writeBytesField(16, crashMapEntry)
            }
        }
    }

    private fun pbMessage(block: PbWriter.() -> Unit): ByteArray = PbWriter().apply(block).toByteArray()

    private class PbWriter {
        private val out = ByteArrayOutputStream()
        fun writeVarintField(field: Int, value: Long) {
            writeVarint((field.toLong() shl 3) or 0L)
            writeVarint(value)
        }
        fun writeStringField(field: Int, value: String) = writeBytesField(field, value.toByteArray(Charsets.UTF_8))
        fun writeBytesField(field: Int, value: ByteArray) {
            writeVarint((field.toLong() shl 3) or 2L)
            writeVarint(value.size.toLong())
            out.write(value)
        }
        private fun writeVarint(raw: Long) {
            var v = raw
            while ((v and 0x7FL.inv()) != 0L) {
                out.write(((v.toInt() and 0x7F) or 0x80))
                v = v ushr 7
            }
            out.write(v.toInt() and 0x7F)
        }
        fun toByteArray(): ByteArray = out.toByteArray()
    }

    private fun storedReport(index: Int) = CrashReport(
        reportId = "r$index", appVersion = "1", versionCode = 1, buildType = "test",
        osVersion = "1", androidSdk = 30, deviceModel = "test", abi = "arm64-v8a",
        kind = CrashKind.UNCAUGHT, createdAt = CrashReport.formatUtcIso(index.toLong()),
        timestampMs = index.toLong(), fingerprint = "f$index", summary = "report",
        breadcrumbs = emptyList(), stackTrace = "",
    )

    @Test
    fun `a marker leaves the report as it is, and an inline flag still counts`() {
        val dir = Files.createTempDirectory("reports").toFile()
        try {
            val main = CrashStorage(dir)
            val rescue = CrashStorage(dir)
            val report = storedReport(1)
            val body = requireNotNull(main.save(report))
            val original = body.readBytes()
            val timestamp = body.lastModified()
            main.markPrompted(report.reportId)
            rescue.save(report.copy(summary = "changed"))
            assertTrue(original.contentEquals(body.readBytes()))
            assertEquals(timestamp, body.lastModified())
            assertTrue(dir.resolve("report_1_r1.prompted").isFile)
            assertTrue(rescue.list().single().prompted)

            val legacy = storedReport(2).copy(prompted = true)
            dir.resolve("report_2_r2.json").writeText(legacy.toDiskJson())
            assertTrue(main.get("r2")!!.prompted)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `a corrupt marker does not hide the report`() {
        val dir = Files.createTempDirectory("reports").toFile()
        try {
            val storage = CrashStorage(dir)
            val report = storedReport(1).copy(kind = CrashKind.LMK, prompted = true)
            requireNotNull(storage.save(report))
            assertTrue(dir.resolve("report_1_r1.prompted").isFile)
            dir.resolve("report_1_r1.prompted").writeText("{")
            assertEquals(report.reportId, storage.list().single().reportId)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `clear tolerates an inaccessible report directory`() {
        val file = Files.createTempFile("reports", ".tmp").toFile()
        try {
            CrashStorage(file).clearAll()
            assertTrue(file.isFile)
        } finally {
            file.delete()
        }
    }

    @Test
    fun `eviction and clearing remove report artifacts while preserving diagnostic counters`() {
        val dir = Files.createTempDirectory("reports").toFile()
        try {
            val storage = CrashStorage(dir)
            storage.writeExitCursor(123)
            dir.resolve("loop_guard.txt").writeText("guard")
            for (i in 1..6) {
                requireNotNull(storage.save(storedReport(i).copy(prompted = true)))
            }
            assertTrue(dir.list().orEmpty().none { it.startsWith("report_1_") })
            // Beside a report there can be files of an earlier version.
            val orphans = listOf("prompted", "other").map { dir.resolve("report_0_orphan.$it") }
            orphans.forEach { it.writeText("{}") }
            storage.save(storedReport(7))
            assertTrue(orphans.none { it.exists() })
            val kept = dir.resolve(dir.list().orEmpty().first { it.startsWith("report_7_") }.removeSuffix("json") + "other")
            kept.writeText("{}")
            assertEquals(5, storage.list().size)
            dir.resolve(".report_stale.tmp").writeText("partial")
            storage.clearAll()
            assertTrue(dir.list().orEmpty().none { it.startsWith("report_") || it.startsWith(".report_") })
            assertEquals(123L, storage.readExitCursor())
            assertEquals("guard", dir.resolve("loop_guard.txt").readText())
        } finally {
            dir.deleteRecursively()
        }
    }
}
