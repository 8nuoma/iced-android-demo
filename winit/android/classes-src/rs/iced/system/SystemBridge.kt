package rs.iced.system

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.provider.Settings
import android.util.Log
import android.view.HapticFeedbackConstants
import android.view.View
import android.view.Window
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.Toast
import java.util.ArrayDeque

/**
 * System APIs for Rust: UI work is recorded under the monitor and applied by [run] on the
 * Java main thread; direct calls only reach a system service.
 */
class SystemBridge private constructor() : Runnable {
    companion object {
        const val PAGE_WIFI = 0

        const val PAGE_BLUETOOTH = 1

        const val PAGE_LOCATION = 2

        const val PAGE_DISPLAY = 3

        const val PAGE_NOTIFICATION = 4

        const val PAGE_SOUND = 5

        const val PAGE_AIRPLANE = 6

        const val PAGE_DATA_USAGE = 7

        const val PAGE_APP_DETAILS = 8

        const val HAPTIC_LIGHT = 0

        const val HAPTIC_MEDIUM = 1

        const val HAPTIC_HEAVY = 2

        const val HAPTIC_SELECTION = 3

        const val NETWORK_KIND_NONE = 0

        const val NETWORK_KIND_WIFI = 1

        const val NETWORK_KIND_CELLULAR = 2

        const val NETWORK_KIND_ETHERNET = 3

        const val NETWORK_KIND_OTHER = 4

        const val RESULT_OK = 0

        const val RESULT_SERVICE_UNAVAILABLE = -2

        const val RESULT_UNAVAILABLE_TARGET = -3

        const val RESULT_DENIED = -4

        private const val TAG = "icedSystem"

        private const val CLIP_LABEL = "iced"

        private const val PACKAGE_URI_PREFIX = "package:"

        // Sentinel the platform uses when it has no temperature reading.
        private const val MISSING_TEMPERATURE = Int.MIN_VALUE

        // EXTRA_TEMPERATURE is tenths of a degree Celsius.
        private const val TEMPERATURE_TENTHS_PER_CELSIUS = 10

        private val INSTANCE = SystemBridge()

        @JvmStatic
        fun runnable(): Runnable = INSTANCE
    }

    // Pending requests are written under the instance monitor and snapshotted by run().
    private var activity: Activity? = null
    private val pendingToasts = ArrayDeque<String>()
    private val pendingHaptics = ArrayDeque<Int>()
    private var brightnessPending = false
    private var brightnessOverride = 0f
    private var secureWindowPending = false
    private var secureWindowEnabled = false
    private var navigationBarIconsPending = false
    private var navigationBarDarkIconsEnabled = false
    private var navigationBarContrastPending = false
    private var navigationBarContrastEnforced = false
    private var refreshRatePending = false
    private var refreshRate = 0f

    fun requestToast(activity: Activity, text: String) {
        synchronized(this) {
            this.activity = activity
            pendingToasts.add(text)
        }
    }

    fun requestHaptic(activity: Activity, kind: Int) {
        synchronized(this) {
            this.activity = activity
            pendingHaptics.add(kind)
        }
    }

    fun requestBrightness(activity: Activity, level: Float) {
        synchronized(this) {
            this.activity = activity
            brightnessPending = true
            brightnessOverride = level
        }
    }

    fun requestSecureWindow(activity: Activity, enabled: Boolean) {
        synchronized(this) {
            this.activity = activity
            secureWindowPending = true
            secureWindowEnabled = enabled
        }
    }

    fun requestNavigationBarIcons(activity: Activity, dark: Boolean) {
        synchronized(this) {
            this.activity = activity
            navigationBarIconsPending = true
            navigationBarDarkIconsEnabled = dark
        }
    }

    fun requestNavigationBarContrast(activity: Activity, enforced: Boolean) {
        synchronized(this) {
            this.activity = activity
            navigationBarContrastPending = true
            navigationBarContrastEnforced = enforced
        }
    }

    fun requestRefreshRate(activity: Activity, rate: Float) {
        synchronized(this) {
            this.activity = activity
            refreshRatePending = true
            refreshRate = rate
        }
    }

    // Clears every pending flag before touching the window; a later request is applied next run.
    override fun run() {
        val current: Activity
        val toasts: Array<String>
        val haptics: IntArray
        val brightnessRequested: Boolean
        val brightnessValue: Float
        val secureRequested: Boolean
        val secureEnabled: Boolean
        val iconsRequested: Boolean
        val darkIcons: Boolean
        val contrastRequested: Boolean
        val contrastEnforced: Boolean
        val refreshRequested: Boolean
        val refreshRateValue: Float

        synchronized(this) {
            current = activity ?: return

            toasts = pendingToasts.toTypedArray()
            pendingToasts.clear()

            haptics = IntArray(pendingHaptics.size)
            var index = 0
            for (kind in pendingHaptics) {
                haptics[index++] = kind
            }
            pendingHaptics.clear()

            brightnessRequested = brightnessPending
            brightnessValue = brightnessOverride
            brightnessPending = false

            secureRequested = secureWindowPending
            secureEnabled = secureWindowEnabled
            secureWindowPending = false

            iconsRequested = navigationBarIconsPending
            darkIcons = navigationBarDarkIconsEnabled
            navigationBarIconsPending = false

            contrastRequested = navigationBarContrastPending
            contrastEnforced = navigationBarContrastEnforced
            navigationBarContrastPending = false

            refreshRequested = refreshRatePending
            refreshRateValue = refreshRate
            refreshRatePending = false
        }

        for (text in toasts) {
            showToast(current, text)
        }

        for (kind in haptics) {
            performHaptic(current, kind)
        }

        if (brightnessRequested) {
            applyBrightness(current, brightnessValue)
        }

        if (secureRequested) {
            applySecureWindow(current, secureEnabled)
        }

        if (iconsRequested) {
            applyNavigationBarIcons(current, darkIcons)
        }

        if (contrastRequested) {
            applyNavigationBarContrast(current, contrastEnforced)
        }

        if (refreshRequested && !applyRefreshRate(current, refreshRateValue)) {
            synchronized(this) {
                refreshRate = refreshRateValue
                refreshRatePending = true
            }
        }
    }

    private fun showToast(current: Activity, text: String) {
        Toast.makeText(current, text, Toast.LENGTH_SHORT).show()
    }

    private fun performHaptic(current: Activity, kind: Int) {
        val decor = current.window.decorView
        decor.performHapticFeedback(hapticConstant(kind))
    }

    // VIRTUAL_KEY exists from API 27; the API 26 floor falls back to TEXT_HANDLE_MOVE.
    private fun hapticConstant(kind: Int): Int = when (kind) {
        HAPTIC_MEDIUM -> HapticFeedbackConstants.KEYBOARD_TAP
        HAPTIC_HEAVY -> HapticFeedbackConstants.LONG_PRESS
        HAPTIC_SELECTION ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
                HapticFeedbackConstants.VIRTUAL_KEY
            } else {
                HapticFeedbackConstants.TEXT_HANDLE_MOVE
            }

        else -> HapticFeedbackConstants.CLOCK_TICK
    }

    // Per-window brightness; the system brightness is untouched.
    private fun applyBrightness(current: Activity, level: Float) {
        val window = current.window
        val attributes = window.attributes

        attributes.screenBrightness = level
        window.attributes = attributes
    }

    private fun applySecureWindow(current: Activity, enabled: Boolean) {
        val window = current.window
        val flag = WindowManager.LayoutParams.FLAG_SECURE

        if (enabled) {
            window.addFlags(flag)
        } else {
            window.clearFlags(flag)
        }
    }

    private fun applyNavigationBarIcons(current: Activity, dark: Boolean) {
        val window = current.window

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            applyNavigationBarIconsWithController(window, dark)
        } else {
            applyNavigationBarIconsWithLegacyFlags(window, dark)
        }
    }

    // A detached decor has no controller yet; the next request applies it.
    private fun applyNavigationBarIconsWithController(window: Window, dark: Boolean) {
        val controller: WindowInsetsController = window.insetsController ?: return

        val appearance = WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS

        controller.setSystemBarsAppearance(if (dark) appearance else 0, appearance)
    }

    // Read-modify-write: the system UI bridge owns the other bits of the same mask.
    @Suppress("DEPRECATION")
    private fun applyNavigationBarIconsWithLegacyFlags(window: Window, dark: Boolean) {
        val decor = window.decorView
        var flags = decor.systemUiVisibility

        flags = if (dark) {
            flags or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
        } else {
            flags and View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR.inv()
        }
        decor.systemUiVisibility = flags
    }

    private fun applyNavigationBarContrast(current: Activity, enforced: Boolean) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            current.window.isNavigationBarContrastEnforced = enforced
        }
    }

    // Attributes set on a detached decor are ignored, so re-post for the first frame.
    private fun applyRefreshRate(current: Activity, rate: Float): Boolean {
        val window = current.window
        val decor = window.decorView

        if (!decor.isAttachedToWindow) {
            decor.post(this)
            return false
        }

        val attributes = window.attributes
        attributes.preferredRefreshRate = rate
        window.attributes = attributes

        return true
    }

    fun openSettings(activity: Activity, page: Int): Int {
        val intent: Intent = when (page) {
            PAGE_WIFI -> Intent(Settings.ACTION_WIFI_SETTINGS)
            PAGE_BLUETOOTH -> Intent(Settings.ACTION_BLUETOOTH_SETTINGS)
            PAGE_LOCATION -> Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS)
            PAGE_DISPLAY -> Intent(Settings.ACTION_DISPLAY_SETTINGS)
            PAGE_NOTIFICATION -> Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
            PAGE_SOUND -> Intent(Settings.ACTION_SOUND_SETTINGS)
            PAGE_AIRPLANE -> Intent(Settings.ACTION_AIRPLANE_MODE_SETTINGS)
            PAGE_DATA_USAGE -> Intent(Settings.ACTION_DATA_USAGE_SETTINGS)
            PAGE_APP_DETAILS -> Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                .setData(Uri.parse(PACKAGE_URI_PREFIX + activity.packageName))
            else -> {
                Log.w(TAG, "unknown settings page code $page")
                return RESULT_UNAVAILABLE_TARGET
            }
        }

        // Started from a non-activity context, so the intent needs NEW_TASK.
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

        return try {
            activity.startActivity(intent)
            RESULT_OK
        } catch (missing: ActivityNotFoundException) {
            Log.w(TAG, "no activity handles ${intent.action}", missing)
            RESULT_UNAVAILABLE_TARGET
        }
    }

    // Null receiver reads the sticky broadcast without registering; flags overload is API 33+.
    @Suppress("DEPRECATION")
    fun batteryStatus(activity: Activity): DoubleArray? {
        val status = activity.registerReceiver(
            null,
            IntentFilter(Intent.ACTION_BATTERY_CHANGED)
        ) ?: return null

        val level = status.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = status.getIntExtra(BatteryManager.EXTRA_SCALE, -1)

        if (level < 0 || scale <= 0) {
            return null
        }

        val state = status.getIntExtra(
            BatteryManager.EXTRA_STATUS,
            BatteryManager.BATTERY_STATUS_UNKNOWN
        )
        val tenths = status.getIntExtra(
            BatteryManager.EXTRA_TEMPERATURE,
            MISSING_TEMPERATURE
        )

        val charging = state == BatteryManager.BATTERY_STATUS_CHARGING ||
            state == BatteryManager.BATTERY_STATUS_FULL
        val temperature = if (tenths == MISSING_TEMPERATURE) {
            Double.NaN
        } else {
            tenths.toDouble() / TEMPERATURE_TENTHS_PER_CELSIUS
        }

        return doubleArrayOf(
            level.toDouble() / scale.toDouble(),
            temperature,
            if (charging) 1.0 else 0.0
        )
    }

    // Needs ACCESS_NETWORK_STATE; a denial is reported as null.
    fun networkStatus(activity: Activity): IntArray? {
        val manager = activity.getSystemService(Context.CONNECTIVITY_SERVICE)
            as? ConnectivityManager
            ?: return null

        return try {
            val network = manager.activeNetwork
            val capabilities = network?.let { manager.getNetworkCapabilities(it) }

            val metered = manager.isActiveNetworkMetered
            val connected = capabilities != null
            val transport = if (capabilities == null) {
                NETWORK_KIND_NONE
            } else {
                transportOf(capabilities)
            }
            intArrayOf(transport, if (metered) 1 else 0, if (connected) 1 else 0)
        } catch (denied: SecurityException) {
            Log.w(TAG, "network status needs ACCESS_NETWORK_STATE", denied)
            null
        }
    }

    private fun transportOf(capabilities: NetworkCapabilities): Int {
        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
            return NETWORK_KIND_WIFI
        }

        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) {
            return NETWORK_KIND_CELLULAR
        }

        if (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) {
            return NETWORK_KIND_ETHERNET
        }

        return NETWORK_KIND_OTHER
    }

    // Android 10+ only allows the focused window to read; a denial looks like an empty clip.
    fun readClipboardHtml(activity: Activity): String? {
        val manager = activity.getSystemService(Context.CLIPBOARD_SERVICE)
            as? ClipboardManager
            ?: return null

        return try {
            val clip = manager.primaryClip

            if (clip == null || clip.itemCount == 0) {
                null
            } else {
                clip.getItemAt(0).htmlText
            }
        } catch (denied: SecurityException) {
            Log.w(TAG, "clipboard read denied", denied)
            null
        }
    }

    fun writeClipboardHtml(activity: Activity, html: String, plain: String): Int {
        val manager = activity.getSystemService(Context.CLIPBOARD_SERVICE)
            as? ClipboardManager
            ?: return RESULT_SERVICE_UNAVAILABLE

        return try {
            manager.setPrimaryClip(ClipData.newHtmlText(CLIP_LABEL, plain, html))
            RESULT_OK
        } catch (denied: SecurityException) {
            Log.w(TAG, "clipboard write denied", denied)
            RESULT_DENIED
        }
    }

    fun hingeAngle(): Float = HingeBridge.angle()
}
