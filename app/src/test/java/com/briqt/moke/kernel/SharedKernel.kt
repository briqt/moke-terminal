package com.briqt.moke.kernel

import com.briqt.moke.MokeApplication
import java.io.FileDescriptor
import java.io.FileOutputStream
import java.io.PrintStream
import java.io.Serializable
import java.lang.reflect.Method
import org.robolectric.annotation.Config
import org.robolectric.config.ConfigurationRegistry
import org.robolectric.pluginapi.TestEnvironmentLifecyclePlugin
import org.robolectric.pluginapi.config.Configurer

// The native singleton and system properties span test class loaders.
internal const val KERNEL_FAILURE = "com.briqt.moke.test.kernelFailure"

internal fun kernelUnavailable(): Boolean = System.getProperty(KERNEL_FAILURE) != null

internal fun checkSharedKernel() {
    System.getProperty(KERNEL_FAILURE)?.let { error(it) }
}

internal fun markKernelUnavailable(failure: Throwable) {
    val origin = runCatching { ConfigurationRegistry.get(TestMethod::class.java).name }
        .getOrElse { "unknown test ($it)" }
    val reason = "Shared kernel unavailable after teardown failed in $origin: $failure"
    System.getProperties().putIfAbsent(KERNEL_FAILURE, reason)
}

/**
 * A failure on a thread nobody waits for ends the process through the application's own handler, and no test reports
 * it. This leaves its trace in the build log, past the captured output, which is lost with the process.
 */
private class UncaughtTrace(private val next: Thread.UncaughtExceptionHandler) : Thread.UncaughtExceptionHandler {
    override fun uncaughtException(thread: Thread, failure: Throwable) {
        try {
            val log = PrintStream(FileOutputStream(FileDescriptor.err), true)
            log.println("Uncaught on ${thread.name}")
            failure.printStackTrace(log)
        } catch (_: Throwable) {
            // Without memory there may be no trace, but the process still has to end.
        } finally {
            next.uncaughtException(thread, failure)
        }
    }
}

// Every kind of application a test runs with installs a handler of its own, which passes on to the one before. Each
// is wrapped once and never changed, so that the chain always comes to its end. The test class loaders each have this
// class, so it is told by name.
private fun traceUncaught() {
    val current = Thread.getDefaultUncaughtExceptionHandler() ?: return
    if (current.javaClass.name != UncaughtTrace::class.java.name) Thread.setDefaultUncaughtExceptionHandler(UncaughtTrace(current))
}

// Application startup can open the store before any test rule or setup method runs.
internal class KernelApplicationGuard : TestEnvironmentLifecyclePlugin {
    override fun onSetupApplicationState() {
        traceUncaught()
        val application = ConfigurationRegistry.get(Config::class.java).application.java
        if (application.name == MokeApplication::class.java.name || application == Config.DEFAULT_APPLICATION) {
            checkSharedKernel()
        }
    }
}

// Keep the method available through teardown, including calls from @After.
internal class TestMethod(val name: String) : Serializable

internal class TestMethodConfigurer : Configurer<TestMethod> {
    override fun getConfigClass() = TestMethod::class.java
    override fun defaultConfig() = TestMethod("unknown test")
    override fun getConfigFor(packageName: String): TestMethod? = null
    override fun getConfigFor(testClass: Class<*>): TestMethod? = null
    override fun getConfigFor(method: Method) = TestMethod("${method.declaringClass.name}#${method.name}")
    override fun merge(parent: TestMethod, child: TestMethod) = child
}
