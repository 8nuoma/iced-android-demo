@file:JvmName("ConfigurationBridge")

package rs.iced.system

import android.app.Activity
import android.content.res.Configuration
import android.util.DisplayMetrics

// Reads framework state only; safe from the native event-loop thread, no UI hop.

/** Raw `Configuration.uiMode`; the caller applies the night mask. */
fun uiMode(activity: Activity): Int = configuration(activity).uiMode

/** System font scale; 1.0 is the platform default. */
fun fontScale(activity: Activity): Float = configuration(activity).fontScale

/** Primary locale as a BCP-47 tag; `null` when none is configured. */
fun locale(activity: Activity): String? {
    val locales = configuration(activity).locales

    if (locales.isEmpty) {
        return null
    }

    return locales[0].toLanguageTag()
}

/** Physical pixels per dp of the activity's display. */
fun density(activity: Activity): Float {
    val metrics: DisplayMetrics = activity.resources.displayMetrics

    return metrics.density
}

/** `1` is right-to-left, `0` left-to-right. */
fun layoutDirection(activity: Activity): Int = configuration(activity).layoutDirection

/** Usable window width in whole dp; `0` before a window exists. */
fun widthDp(activity: Activity): Int = configuration(activity).screenWidthDp

/** Usable window height in whole dp; excludes system bars. */
fun heightDp(activity: Activity): Int = configuration(activity).screenHeightDp

private fun configuration(activity: Activity): Configuration {
    val resources = activity.resources

    return resources.configuration
}
