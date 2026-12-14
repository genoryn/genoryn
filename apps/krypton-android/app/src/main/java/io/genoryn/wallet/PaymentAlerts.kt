package io.genoryn.wallet

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build

/** Remember only the last checked height per wallet. A first scan or restore
 * establishes a quiet baseline. Never announce a pending or replayed receipt. */
internal data class ReceiptCheck(val height: Long, val received: Boolean) {
    companion object {
        fun next(previous: Long, sync: LightSyncView, receipt: Long?): ReceiptCheck? {
            val height = sync.verified ?: return null
            if (height < 0 || height <= previous || sync.problem.isNotBlank()) return null
            if (previous < 0 && !sync.complete) return null
            return ReceiptCheck(height, previous >= 0 && receipt != null && receipt > previous && receipt <= height)
        }
    }
}

/** Local notifications only. No wallet details, network service, or credentials
 * are passed to the system. In-app audio is separately user configurable. */
internal object PaymentAlerts {
    const val CHANNEL = "wallet_payments"
    private const val RECEIVED = 100
    private const val SENT = 101

    fun needsPermission(context: Context) = Build.VERSION.SDK_INT >= 33 &&
        context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED

    fun available(context: Context): Boolean = runCatching {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return false
        !needsPermission(context) && manager.areNotificationsEnabled() &&
            manager.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
    }.getOrDefault(false)

    fun clear(context: Context) {
        runCatching {
            val manager = context.getSystemService(NotificationManager::class.java) ?: return
            manager.cancel(RECEIVED)
            manager.cancel(SENT)
        }
    }

    fun post(context: Context, received: Boolean, label: String, message: String) {
        // Notification failures must never change the result of a payment.
        runCatching {
            if (!available(context)) return
            val manager = context.getSystemService(NotificationManager::class.java) ?: return
            val channel = NotificationChannel(CHANNEL, label, NotificationManager.IMPORTANCE_LOW).apply {
                lockscreenVisibility = Notification.VISIBILITY_SECRET
                setSound(null, null)
            }
            manager.createNotificationChannel(channel)
            val notification = build(context, message)
            if (Build.VERSION.SDK_INT < 33 ||
                context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) {
                manager.notify(if (received) RECEIVED else SENT, notification)
            }
        }
    }

    internal fun build(context: Context, message: String): Notification {
        val launch = Intent(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val open = PendingIntent.getActivity(context, 0, launch, PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_payment)
            .setContentTitle(message)
            .setCategory(Notification.CATEGORY_STATUS)
            .setContentIntent(open)
            .setAutoCancel(true)
            .setLocalOnly(true)
            .setVisibility(Notification.VISIBILITY_SECRET)
            .build()
    }
}
