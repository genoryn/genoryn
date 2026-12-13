package io.genoryn.wallet

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri

data class UpdateInfo(val version: String, val versionCode: Long, val assetName: String, val url: String, val sha256: String)

/** Opens Google's own listing; Play controls availability, download and installation. */
object PlayStoreListing {
    fun open(activity: Activity) {
        val id = "io.genoryn.wallet"
        try {
            activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=$id"))
                .setPackage("com.android.vending"))
        } catch (_: ActivityNotFoundException) {
            activity.startActivity(Intent(Intent.ACTION_VIEW,
                Uri.parse("https://play.google.com/store/apps/details?id=$id")))
        }
    }
}
