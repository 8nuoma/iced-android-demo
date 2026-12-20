package rs.iced.system

import android.content.Context
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.os.Build
import android.util.Log

/**
 * Reports the hinge angle of a foldable: 0 folded, 180 flat, [UNAVAILABLE] without a sensor.
 */
object HingeBridge {
    private const val UNAVAILABLE = -1f

    private const val TAG = "icedHinge"

    // Sensor.TYPE_HINGE_ANGLE, which only exists from API 30.
    private const val TYPE_HINGE_ANGLE = 36

    @Volatile
    private var angle: Float = UNAVAILABLE

    @Volatile
    private var manager: SensorManager? = null

    // Keeps the listener referenced so the platform does not collect it.
    private var listener: SensorEventListener? = null

    // A second android_main re-registers; detach first so two activities never both write.
    @JvmStatic
    fun attach(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            return
        }

        val systemManager = context.getSystemService(Context.SENSOR_SERVICE)
            as? SensorManager ?: return

        val sensor = systemManager.getDefaultSensor(TYPE_HINGE_ANGLE)
        if (sensor == null) {
            Log.i(TAG, "no hinge angle sensor on this device")
            return
        }

        detach()

        val registered = Listener()
        val accepted = systemManager.registerListener(
            registered,
            sensor,
            SensorManager.SENSOR_DELAY_NORMAL
        )

        if (accepted) {
            manager = systemManager
            listener = registered
            Log.i(TAG, "hinge angle sensor registered")
        } else {
            Log.w(TAG, "the platform refused the hinge angle listener")
        }
    }

    @JvmStatic
    fun detach() {
        val registered = listener ?: return
        manager?.unregisterListener(registered)
        listener = null
    }

    @JvmStatic
    fun angle(): Float = angle

    // Named class: the DEX build rejects synthetic classes in this package.
    private class Listener : SensorEventListener {
        override fun onSensorChanged(event: SensorEvent) {
            angle = event.values.firstOrNull() ?: UNAVAILABLE
        }

        override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {
            // Accuracy does not change how the angle is reported.
        }
    }
}
