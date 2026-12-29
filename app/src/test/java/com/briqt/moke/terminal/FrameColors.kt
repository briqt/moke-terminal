package com.briqt.moke.terminal

import com.termux.view.DrawSource

/** The ground of the first [columns] cells of [row]. */
internal fun backgrounds(frame: VtFrame, row: Int, columns: Int) = cells(frame, row, columns, true) { it.background(false) }
/** The color of the text there, or -1 where nothing is written. */
internal fun inks(frame: VtFrame, row: Int, columns: Int) = cells(frame, row, columns, false) { it.foreground(false) }

private fun cells(frame: VtFrame, row: Int, columns: Int, grounds: Boolean, color: (DrawSource.Run) -> Int): List<Int> {
    val cells = IntArray(columns) { -1 }
    frame.row(row).visitRuns(grounds, false, object : DrawSource.Sink {
        override fun gridAligned(text: CharArray, start: Int, count: Int, width: Int, flags: Int) = true
        override fun drawRun(row: DrawSource.Row, run: DrawSource.Run) {
            for (column in run.column() until run.column() + run.columns()) if (column < columns) cells[column] = color(run)
        }
    })
    frame.close()
    return cells.toList()
}
