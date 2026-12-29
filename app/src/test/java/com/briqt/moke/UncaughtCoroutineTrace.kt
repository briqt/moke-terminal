package com.briqt.moke

import java.io.FileOutputStream
import java.io.FileDescriptor
import java.io.PrintStream
import kotlin.coroutines.AbstractCoroutineContextElement
import kotlin.coroutines.CoroutineContext
import kotlinx.coroutines.CoroutineExceptionHandler

/**
 * A failure in a coroutine nobody waits for ends the test process, and no test reports it. This leaves its trace in
 * the build log. It writes past the captured output, which is lost with the process.
 */
class UncaughtCoroutineTrace : AbstractCoroutineContextElement(CoroutineExceptionHandler), CoroutineExceptionHandler {
    override fun handleException(context: CoroutineContext, exception: Throwable) {
        PrintStream(FileOutputStream(FileDescriptor.err), true).println("Uncaught in $context\n" + exception.stackTraceToString())
    }
}
