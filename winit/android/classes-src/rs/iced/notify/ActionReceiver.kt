package rs.iced.notify

import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import java.util.concurrent.ConcurrentLinkedQueue

/**
 * Queues notification action taps for Rust: main-thread writer, event-loop reader.
 */
class ActionReceiver : BroadcastReceiver() {
    class Action(@JvmField val id: Int, @JvmField val data: String?)

    override fun onReceive(context: Context?, intent: Intent?) {
        if (intent == null || !intent.hasExtra(EXTRA_ACTION_ID)) {
            Log.w(TAG, "action broadcast without $EXTRA_ACTION_ID; ignored")
            return
        }

        val actionId = intent.getIntExtra(EXTRA_ACTION_ID, 0)

        // An inline reply carries its text in RemoteInput results, not the action extra.
        val reply = RemoteInput.getResultsFromIntent(intent)
            ?.getCharSequence(KEY_REPLY)
            ?.toString()
        val data = reply ?: intent.getStringExtra(EXTRA_ACTION_DATA)

        PENDING.add(Action(actionId, data))

        while (PENDING.size > MAX_PENDING) {
            PENDING.poll()
        }
    }

    companion object {
        const val ACTION_NOTIFICATION_ACTION = "rs.iced.notify.ACTION"

        const val EXTRA_ACTION_ID = "rs.iced.notify.ACTION_ID"

        const val EXTRA_ACTION_DATA = "rs.iced.notify.ACTION_DATA"

        const val KEY_REPLY = "rs.iced.notify.REPLY"

        private const val TAG = "icedNotify"

        private const val MAX_PENDING = 32

        private val PENDING = ConcurrentLinkedQueue<Action>()

        @JvmStatic
        fun hasPending(): Boolean = !PENDING.isEmpty()

        @JvmStatic
        fun poll(): Action? = PENDING.poll()
    }
}
