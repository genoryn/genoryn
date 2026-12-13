package io.genoryn.wallet

import android.app.Activity
import android.content.Context
import java.io.File

/** Play owns app updates. This variant has no executable downloader or installer. */
@Suppress("UNUSED_PARAMETER")
class UpdateManager(context: Context) {
    fun shouldCheck(): Boolean = false
    fun check(): UpdateInfo? = null
    fun cachedUpdate(): Pair<UpdateInfo, File>? = null
    fun download(info: UpdateInfo): File = error("Updates are managed by Google Play.")
    suspend fun install(activity: Activity, file: File): Boolean = error("Updates are managed by Google Play.")
}
