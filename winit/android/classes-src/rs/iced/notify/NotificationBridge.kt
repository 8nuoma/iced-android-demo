package rs.iced.notify

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.net.Uri
import android.provider.Settings
import android.util.Log

/**
 * Static bridge that posts notifications; safe off the main thread, no `R` class.
 */
class NotificationBridge private constructor() {
    companion object {
        private const val REPLY_REQUEST_OFFSET = 0x10000

        private const val RESULT_OK = 0

        private const val RESULT_NO_CONTEXT = -1

        private const val RESULT_NO_SERVICE = -2

        private const val RESULT_INVALID_ARGUMENT = -3

        private const val RESULT_INVALID_IMPORTANCE = -4

        private const val RESULT_NO_LAUNCH_INTENT = -5

        private const val RESULT_REJECTED = -6

        private const val RESULT_NOTIFICATIONS_DISABLED = -7

        private const val IMPORTANCE_UNSPECIFIED = -1000

        // FLAG_IMMUTABLE is required from API 31; UPDATE_CURRENT keeps a reposted intent current.
        private const val PENDING_INTENT_FLAGS =
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

        private const val ANDROID_RESOURCE_PACKAGE = "android"

        private const val ANDROID_ICON = android.R.drawable.ic_dialog_info

        // filterEquals ignores extras, so the action id in the data keeps buttons distinct.
        private const val ACTION_DATA_PREFIX = "iced-notification-action://"

        private val NOTIFICATION_AUDIO_ATTRIBUTES: AudioAttributes =
            AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_NOTIFICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                .build()

        private const val TAG = "icedNotify"

        // Written once by attach, read from any thread.
        @Volatile
        private var context: Context? = null

        @JvmStatic
        fun attach(context: Context) {
            val application = context.applicationContext
            NotificationBridge.context = application ?: context
        }

        /**
         * A channel keeps its first importance, sound and vibration; later changes are ignored.
         * Android 13+ silently drops notifications without POST_NOTIFICATIONS.
         */
        @Suppress("LongParameterList", "CyclomaticComplexMethod", "ReturnCount")
        @JvmStatic
        fun post(
            id: Int,
            channelId: String?,
            channelName: String?,
            importance: Int,
            title: String?,
            body: String?,
            deepLink: String?,
            group: String?,
            actionLabels: Array<String?>?,
            actionIds: IntArray?,
            replyId: Int,
            replyLabel: String?,
            replyPlaceholder: String?
        ): Int {
            val current = context ?: return RESULT_NO_CONTEXT

            val manager = current.getSystemService(Context.NOTIFICATION_SERVICE)
                as? NotificationManager
                ?: return RESULT_NO_SERVICE

            if (!manager.areNotificationsEnabled()) {
                Log.w(TAG, "notifications are disabled; notification $id not posted")
                return RESULT_NOTIFICATIONS_DISABLED
            }

            val channelImportance =
                if (importance == IMPORTANCE_UNSPECIFIED) {
                    NotificationManager.IMPORTANCE_DEFAULT
                } else {
                    importance
                }

            if (!isSupportedImportance(channelImportance)) {
                Log.w(TAG, "unsupported importance $importance; notification $id not posted")
                return RESULT_INVALID_IMPORTANCE
            }

            if (channelId.isNullOrEmpty() ||
                channelName.isNullOrEmpty() ||
                title == null ||
                body == null
            ) {
                Log.w(TAG, "missing required argument; notification $id not posted")
                return RESULT_INVALID_ARGUMENT
            }

            val labels = actionLabels
            val ids = actionIds
            val actionCount = labels?.size ?: 0

            if (ids == null || ids.size != actionCount) {
                Log.w(TAG, "action labels and ids differ in length; notification $id not posted")
                return RESULT_INVALID_ARGUMENT
            }

            for (index in 0 until actionCount) {
                if (labels?.get(index) == null) {
                    Log.w(TAG, "action label $index is null; notification $id not posted")
                    return RESULT_INVALID_ARGUMENT
                }
            }

            val content = contentIntent(current, deepLink)
                ?: run {
                    Log.w(TAG, "no launch activity and no deep link; notification $id not posted")
                    return RESULT_NO_LAUNCH_INTENT
                }

            return try {
                createChannel(manager, channelId, channelName, channelImportance)

                val builder = Notification.Builder(current, channelId)
                    .setSmallIcon(ANDROID_ICON)
                    .setContentTitle(title)
                    .setContentText(body)
                    .setAutoCancel(true)
                    .setContentIntent(
                        PendingIntent.getActivity(
                            current,
                            id,
                            content,
                            PENDING_INTENT_FLAGS
                        )
                    )

                if (group != null) {
                    builder.setGroup(group)
                }

                for (index in 0 until actionCount) {
                    val label = requireNotNull(labels?.get(index)) {
                        "action label $index is null"
                    }
                    builder.addAction(
                        createAction(
                            current,
                            id,
                            label,
                            ids[index],
                            deepLink
                        )
                    )
                }

                if (replyId != 0 && replyLabel != null) {
                    builder.addAction(
                        createReplyAction(
                            current,
                            id,
                            replyId,
                            replyLabel,
                            replyPlaceholder
                        )
                    )
                }

                manager.notify(id, builder.build())

                RESULT_OK
            } catch (error: Exception) {
                // Some builds reject some payloads; the caller sees only the code, so log it.
                if (error is IllegalArgumentException || error is SecurityException) {
                    Log.w(TAG, "cannot post notification $id", error)
                    RESULT_REJECTED
                } else {
                    throw error
                }
            }
        }

        // The results PendingIntent must be mutable: the system writes the reply text into it.
        private fun createReplyAction(
            context: Context,
            notificationId: Int,
            replyId: Int,
            label: String,
            placeholder: String?
        ): Notification.Action {
            val remoteInput = RemoteInput.Builder(ActionReceiver.KEY_REPLY)
                .setLabel(placeholder ?: "")
                .build()

            val intent = Intent(
                ActionReceiver.ACTION_NOTIFICATION_ACTION,
                null,
                context,
                ActionReceiver::class.java
            )
                .putExtra(ActionReceiver.EXTRA_ACTION_ID, replyId)
                .putExtra(ActionReceiver.EXTRA_ACTION_DATA, "reply")

            val pending = PendingIntent.getBroadcast(
                context,
                notificationId xor REPLY_REQUEST_OFFSET,
                intent,
                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )

            return Notification.Action.Builder(
                Icon.createWithResource(context, android.R.drawable.ic_menu_send),
                label,
                pending
            )
                .addRemoteInput(remoteInput)
                .build()
        }

        // cancelAll is process-wide: it also removes the audio service's foreground notification.
        @JvmStatic
        fun cancelAll(): Int {
            val current = context ?: return RESULT_NO_CONTEXT

            val manager = current.getSystemService(Context.NOTIFICATION_SERVICE)
                as? NotificationManager
                ?: return RESULT_NO_SERVICE

            manager.cancelAll()

            return RESULT_OK
        }

        // Only brings the activity to the front; CLEAR_TOP/CLEAR_TASK would destroy the iced state.
        private fun contentIntent(current: Context, deepLink: String?): Intent? {
            val intent: Intent
            if (deepLink != null) {
                intent = Intent(Intent.ACTION_VIEW, Uri.parse(deepLink))

                intent.setPackage(current.packageName)
            } else {
                intent = current.packageManager
                    .getLaunchIntentForPackage(current.packageName)
                    ?: return null
            }

            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

            return intent
        }

        // The platform ignores importance, sound and vibration after the first creation.
        private fun createChannel(
            manager: NotificationManager,
            channelId: String,
            channelName: String,
            importance: Int
        ) {
            if (manager.getNotificationChannel(channelId) != null) {
                return
            }

            val channel = NotificationChannel(channelId, channelName, importance)

            channel.enableVibration(true)
            channel.setSound(
                Settings.System.DEFAULT_NOTIFICATION_URI,
                NOTIFICATION_AUDIO_ATTRIBUTES
            )

            manager.createNotificationChannel(channel)
        }

        private fun createAction(
            current: Context,
            notificationId: Int,
            label: String,
            actionId: Int,
            deepLink: String?
        ): Notification.Action {
            val intent = Intent(current, ActionReceiver::class.java)
                .setAction(ActionReceiver.ACTION_NOTIFICATION_ACTION)
                .setData(Uri.parse(ACTION_DATA_PREFIX + actionId))
                .putExtra(ActionReceiver.EXTRA_ACTION_ID, actionId)

            if (deepLink != null) {
                intent.putExtra(ActionReceiver.EXTRA_ACTION_DATA, deepLink)
            }

            val pendingIntent = PendingIntent.getBroadcast(
                current,
                notificationId,
                intent,
                PENDING_INTENT_FLAGS
            )

            val icon = Icon.createWithResource(ANDROID_RESOURCE_PACKAGE, ANDROID_ICON)

            return Notification.Action.Builder(icon, label, pendingIntent).build()
        }

        private fun isSupportedImportance(importance: Int): Boolean =
            importance == NotificationManager.IMPORTANCE_UNSPECIFIED ||
                (
                    importance >= NotificationManager.IMPORTANCE_NONE &&
                        importance <= NotificationManager.IMPORTANCE_MAX
                    )
    }
}
