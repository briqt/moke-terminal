package com.briqt.moke.ui

import com.briqt.moke.core.uniffi.ListProjection
import com.briqt.moke.core.uniffi.mergeGroupDrag

internal fun <T> ListProjection.groups(items: List<T>): List<ReorderGroup<T>> =
    sections.map { section ->
        ReorderGroup(section.key, section.rows.map { items[it.toInt()] }, section.label)
    }

/** Resolve indices against the same snapshot used to render this list, even if a group disappeared. */
internal fun ListProjection.dragOrder(ids: List<String>, groupKey: String, requested: List<String>): List<String> {
    val members = sections.firstOrNull { it.key == groupKey }?.rows.orEmpty()
    return mergeGroupDrag(dragBase.map { ids[it.toInt()] }, members.map { ids[it.toInt()] }, requested)
}
