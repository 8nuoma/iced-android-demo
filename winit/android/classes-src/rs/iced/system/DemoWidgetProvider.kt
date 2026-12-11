package rs.iced.system

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.Intent
import android.util.Log
import android.widget.RemoteViews

/** Home-screen entry point; no `R` class, so the layout and ids resolve by name. */
class DemoWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, appWidgetIds: IntArray) {
        val layout = context.resources.getIdentifier(
            LAYOUT_NAME,
            "layout",
            context.packageName
        )

        if (layout == 0) {
            Log.w(TAG, "no $LAYOUT_NAME layout in ${context.packageName}")
            return
        }

        val launch = context.packageManager
            .getLaunchIntentForPackage(context.packageName)

        if (launch == null) {
            Log.w(TAG, "no launch activity in ${context.packageName}")
            return
        }

        launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

        val pending = PendingIntent.getActivity(
            context,
            0,
            launch,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        val views = RemoteViews(context.packageName, layout)
        views.setOnClickPendingIntent(
            context.resources.getIdentifier(ROOT_ID, "id", context.packageName),
            pending
        )

        manager.updateAppWidget(appWidgetIds, views)
    }

    companion object {
        private const val TAG = "icedWidget"

        private const val LAYOUT_NAME = "widget_demo"

        private const val ROOT_ID = "widget_root"
    }
}
