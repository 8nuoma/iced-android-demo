package rs.iced.activity

import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.ActivityNotFoundException
import android.content.ClipDescription
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Parcelable
import android.provider.Settings
import android.util.Log
import android.util.Rational
import android.view.DragEvent
import android.view.View
import android.view.WindowManager
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import com.google.androidgamesdk.GameActivity
import java.util.concurrent.ConcurrentLinkedQueue
import rs.iced.a11y.AccessibilityBridge
import rs.iced.notify.ActionReceiver
import rs.iced.system.HingeBridge

/**
 * NativeActivity subclass that reports lifecycle callbacks to Rust through [EVENTS].
 * The Java main thread is the only writer; the Rust thread is the only reader.
 */
class IcedActivity : GameActivity() {
    companion object {
        const val EVENT_ACTIVITY_RESULT = 1

        const val EVENT_PERMISSION_RESULT = 2

        const val EVENT_NEW_INTENT = 3

        const val EVENT_PICTURE_IN_PICTURE = 4

        const val EVENT_CONFIGURATION = 5

        // Reported once by BackCallback (API 33+) or onBackPressed; Rust must consume it.
        const val EVENT_BACK = 6

        const val EVENT_FAILURE = 7

        const val EVENT_RESUMED = 8

        const val EVENT_MULTI_WINDOW = 9

        const val EVENT_TRIM_MEMORY = 10

        const val EVENT_DRAG_DROP = 11

        private const val PENDING_INTENT_FLAGS =
            android.app.PendingIntent.FLAG_IMMUTABLE or
                android.app.PendingIntent.FLAG_UPDATE_CURRENT

        private const val ANDROID_RESOURCE_PACKAGE = "android"

        private const val ANDROID_ICON_RESOURCE = android.R.drawable.ic_dialog_info

        private const val TAG = "icedActivity"

        private const val RESULT_OK = 0

        private const val RESULT_NO_RESOLVER = -1

        private const val RESULT_NOT_PERSISTABLE = -2

        private const val MIME_WILDCARD = "*/*"

        private const val MIME_IMAGE = "image/*"

        // Literal, not MediaStore.ACTION_PICK_IMAGES: that field only exists from API 33.
        private const val ACTION_PICK_IMAGES = "android.provider.action.PICK_IMAGES"

        private const val EXTRA_PROCESS_TEXT = "android.intent.extra.PROCESS_TEXT"

        private val EVENTS = ConcurrentLinkedQueue<Event>()

        // Volatile: onDestroy clears it on the main thread while posted requests may run.
        @Volatile
        private var instance: IcedActivity? = null

        private fun buildIntentEvent(intent: Intent?): Event? {
            if (intent == null) {
                return null
            }
            val event = Event()
            event.type = EVENT_NEW_INTENT

            event.text = intent.getStringExtra(Intent.EXTRA_TEXT)
                ?: intent.getCharSequenceExtra(EXTRA_PROCESS_TEXT)?.toString()
            event.mime = intent.type
            event.data = readStreamUri(intent) ?: intent.dataString
            event.uris = readStreamUris(intent)
            return event
        }

        @Suppress("DEPRECATION")
        private fun readStreamUris(intent: Intent): Array<String>? {
            val streams =
                intent.getParcelableArrayListExtra<Parcelable>(Intent.EXTRA_STREAM)
                    ?: return null
            val uris = streams.filterIsInstance<Uri>().map { it.toString() }
            return if (uris.size > 1) uris.toTypedArray() else null
        }

        @Suppress("DEPRECATION")
        private fun readStreamUri(intent: Intent): String? {
            val stream: Parcelable? = intent.getParcelableExtra(Intent.EXTRA_STREAM)
            return if (stream is Uri) stream.toString() else null
        }

        private fun dispatchBack() {
            val event = Event()
            event.type = EVENT_BACK
            EVENTS.add(event)
        }

        private fun enqueueFailure(message: String?) {
            val reason = message ?: "unknown failure"
            Log.w(TAG, reason)
            val event = Event()
            event.type = EVENT_FAILURE
            event.text = reason
            EVENTS.add(event)
        }
    }

    // The event carries no payload, so pollers compare this counter.
    @Volatile
    private var configurationGeneration = 0

    private var pendingSharedContent: Event? = null

    // Kept because setPictureInPictureParams replaces the whole parameter set.
    private var pipNumerator = 1

    private var pipDenominator = 1

    // Public fields, no methods: Rust reads them with GetFieldID, one hop per field.
    class Event {
        @JvmField
        var type: Int = 0

        @JvmField
        var requestCode: Int = 0

        @JvmField
        var resultCode: Int = 0

        @JvmField
        var data: String? = null

        @JvmField
        var text: String? = null

        @JvmField
        var mime: String? = null

        @JvmField
        var flags: Int = 0

        @JvmField
        var permissions: Array<String>? = null

        @JvmField
        var granted: BooleanArray? = null

        @JvmField
        var uris: Array<String>? = null

        @JvmField
        var flag: Boolean = false

        @JvmField
        var level: Int = 0

        @JvmField
        var x: Float = 0f

        @JvmField
        var y: Float = 0f
    }

    // super first: it loads the native library and starts the Rust event loop.
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        instance = this

        // The keyboard shrinks the window instead of covering the content, so
        // the layout sees the reduced height through the resize path.
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)

        AccessibilityBridge.install(this)

        window.decorView.setOnDragListener(DragListener())

        HingeBridge.attach(this)

        captureColdStartSharedContent(intent)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            try {
                BackCallbackRegistrar.register(this)
            } catch (error: RuntimeException) {
                enqueueFailure("cannot register the back callback: ${error.message}")
            }
        }
    }

    override fun onDestroy() {
        instance = null
        super.onDestroy()
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val event = Event()
        event.type = EVENT_ACTIVITY_RESULT
        event.requestCode = requestCode
        event.resultCode = resultCode
        event.data = data?.dataString
        event.text = data?.getStringExtra(Intent.EXTRA_TEXT)
        event.mime = data?.type
        event.flags = data?.flags ?: 0
        event.uris = readResultUris(data)
        EVENTS.add(event)
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        val event = Event()
        event.type = EVENT_PERMISSION_RESULT
        event.requestCode = requestCode
        event.permissions = permissions
        event.granted = BooleanArray(grantResults.size) { index ->
            grantResults[index] == PackageManager.PERMISSION_GRANTED
        }
        EVENTS.add(event)
    }

    // setIntent keeps getIntent in sync, so a later cold-start read is not stale.
    override fun onNewIntent(intent: Intent?) {
        super.onNewIntent(intent)
        setIntent(intent)
        val event = buildIntentEvent(intent)
        if (event != null) {
            EVENTS.add(event)
        }
    }

    override fun onPictureInPictureModeChanged(
        inPictureInPicture: Boolean,
        configuration: Configuration
    ) {
        super.onPictureInPictureModeChanged(inPictureInPicture, configuration)
        val event = Event()
        event.type = EVENT_PICTURE_IN_PICTURE
        event.flag = inPictureInPicture
        EVENTS.add(event)
    }

    override fun onMultiWindowModeChanged(
        isInMultiWindowMode: Boolean,
        configuration: Configuration
    ) {
        super.onMultiWindowModeChanged(isInMultiWindowMode, configuration)
        val event = Event()
        event.type = EVENT_MULTI_WINDOW
        event.flag = isInMultiWindowMode
        EVENTS.add(event)
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        val event = Event()
        event.type = EVENT_TRIM_MEMORY
        event.level = level
        EVENTS.add(event)
    }

    override fun onConfigurationChanged(configuration: Configuration) {
        super.onConfigurationChanged(configuration)
        configurationGeneration++
        val event = Event()
        event.type = EVENT_CONFIGURATION
        EVENTS.add(event)
    }

    // A frozen process returns with stale state; resume is the signal to re-read it.
    override fun onResume() {
        super.onResume()
        val event = Event()
        event.type = EVENT_RESUMED
        EVENTS.add(event)
    }

    // No super and no finish: whether back leaves the screen or the app is a Rust decision.
    @Suppress("DEPRECATION")
    override fun onBackPressed() {
        dispatchBack()
    }

    fun pollEvent(): Event? = EVENTS.poll()

    fun openDocument(mimeTypes: Array<String?>?, requestCode: Int, allowMultiple: Boolean) {
        runOnUiThread(OpenDocumentAction(mimeTypes, requestCode, allowMultiple))
    }

    fun openDirectory(requestCode: Int) {
        runOnUiThread(OpenDirectoryAction(requestCode))
    }

    fun createDocument(title: String, mime: String, requestCode: Int) {
        runOnUiThread(CreateDocumentAction(title, mime, requestCode))
    }

    fun pickImage(requestCode: Int) {
        runOnUiThread(PickImageAction(requestCode))
    }

    fun requestPermissionsWithResult(permissions: Array<String>?, requestCode: Int) {
        runOnUiThread(RequestPermissionsAction(permissions, requestCode))
    }

    fun configurationGeneration(): Int = configurationGeneration

    fun enterPictureInPicture(numerator: Int, denominator: Int) {
        runOnUiThread(EnterPictureInPictureAction(numerator, denominator))
    }

    // The system owns touches in the pinned window; actions are the only way to offer controls.
    fun setPictureInPictureActions(actionIds: IntArray?, actionLabels: Array<String?>?) {
        runOnUiThread(SetPictureInPictureActionsAction(actionIds, actionLabels))
    }

    fun isInPictureInPicture(): Boolean {
        // API 26 introduced the mode; the guard keeps the reference off older releases.
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && isInPictureInPictureMode
    }

    // No public exit API; re-fronting the singleTask activity is how the system's expand works.
    fun exitPictureInPicture() {
        runOnUiThread(ExitPictureInPictureAction())
    }

    override fun shouldShowRequestPermissionRationale(permission: String): Boolean =
        super.shouldShowRequestPermissionRationale(permission)

    fun openAppSettings() {
        runOnUiThread(OpenAppSettingsAction())
    }

    // Runs on the calling thread; asking for a mode the result did not grant throws.
    fun persistUriPermission(uri: String, modeFlags: Int): Int {
        val resolver = contentResolver
            ?: run {
                Log.w(TAG, "cannot persist a URI grant without a content resolver")
                return RESULT_NO_RESOLVER
            }

        return try {
            resolver.takePersistableUriPermission(Uri.parse(uri), modeFlags)
            RESULT_OK
        } catch (error: SecurityException) {
            Log.w(TAG, "the platform did not grant a persistable URI permission: ${error.message}")
            RESULT_NOT_PERSISTABLE
        } catch (error: RuntimeException) {
            Log.w(TAG, "cannot persist the URI permission: ${error.message}")
            RESULT_NOT_PERSISTABLE
        }
    }

    // Cold start only: the launch intent is available before Rust starts polling.
    @Synchronized
    fun takeSharedContent(): Event? {
        val shared = pendingSharedContent
        pendingSharedContent = null
        return shared
    }

    private fun captureColdStartSharedContent(intent: Intent?) {
        if (intent == null || Intent.ACTION_SEND != intent.action) {
            return
        }
        val event = buildIntentEvent(intent) ?: return
        synchronized(this) {
            pendingSharedContent = event
        }
    }

    private class DragListener : View.OnDragListener {
        override fun onDrag(view: View, event: DragEvent): Boolean = when (event.action) {
            DragEvent.ACTION_DRAG_STARTED -> accepts(event.clipDescription)
            DragEvent.ACTION_DROP -> recordDrop(event)
            else -> false
        }

        private fun recordDrop(event: DragEvent): Boolean {
            val record = Event()
            record.type = EVENT_DRAG_DROP
            val clip = event.clipData
            val uris = ArrayList<String>()

            if (clip != null) {
                for (index in 0 until clip.itemCount) {
                    clip.getItemAt(index).uri?.let { uris.add(it.toString()) }
                }
            }

            record.uris = uris.toTypedArray()
            record.text = clip?.getItemAt(0)?.text?.toString()
            record.x = event.x
            record.y = event.y
            EVENTS.add(record)
            return true
        }

        private fun accepts(description: ClipDescription?): Boolean {
            if (description == null) {
                return false
            }

            return description.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST) ||
                description.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) ||
                description.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML)
        }
    }

    private class OpenDocumentAction(
        private val mimeTypes: Array<String?>?,
        private val requestCode: Int,
        private val allowMultiple: Boolean
    ) : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("openDocument called after the activity was destroyed")
                return
            }
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT)
            intent.addCategory(Intent.CATEGORY_OPENABLE)

            intent.addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
            )
            val types = mimeTypes ?: emptyArray<String?>()
            val wildcard = types.isEmpty() ||
                types[0].isNullOrEmpty() ||
                MIME_WILDCARD == types[0]
            intent.type = if (wildcard) MIME_WILDCARD else types[0]
            if (!wildcard) {
                intent.putExtra(Intent.EXTRA_MIME_TYPES, types)
            }
            if (allowMultiple) {
                intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
            }
            try {
                activity.startActivityForResult(intent, requestCode)
            } catch (error: ActivityNotFoundException) {
                enqueueFailure("no activity handles ACTION_OPEN_DOCUMENT: ${error.message}")
            } catch (error: RuntimeException) {
                enqueueFailure("cannot open the document picker: ${error.message}")
            }
        }
    }

    // Multi-select returns items in clipData; data alone names only the first one.
    private fun readResultUris(intent: Intent?): Array<String>? {
        if (intent == null) {
            return null
        }

        val uris = LinkedHashSet<String>()
        intent.data?.let { uris.add(it.toString()) }
        val clip = intent.clipData
        if (clip != null) {
            for (index in 0 until clip.itemCount) {
                clip.getItemAt(index).uri?.let { uris.add(it.toString()) }
            }
        }

        return if (uris.size > 1) uris.toTypedArray() else null
    }

    private class OpenDirectoryAction(private val requestCode: Int) : Runnable {
        @Suppress("TooGenericExceptionCaught")
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("openDirectory called after the activity was destroyed")
                return
            }
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
            intent.addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
            )
            try {
                activity.startActivityForResult(intent, requestCode)
            } catch (error: ActivityNotFoundException) {
                enqueueFailure("no activity handles ACTION_OPEN_DOCUMENT_TREE: ${error.message}")
            } catch (error: RuntimeException) {
                enqueueFailure("cannot open the directory picker: ${error.message}")
            }
        }
    }

    private class CreateDocumentAction(
        private val title: String,
        private val mime: String,
        private val requestCode: Int
    ) : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("createDocument called after the activity was destroyed")
                return
            }
            val intent = Intent(Intent.ACTION_CREATE_DOCUMENT)
            intent.addCategory(Intent.CATEGORY_OPENABLE)

            intent.addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
            )
            intent.type = mime
            intent.putExtra(Intent.EXTRA_TITLE, title)
            try {
                activity.startActivityForResult(intent, requestCode)
            } catch (error: ActivityNotFoundException) {
                enqueueFailure("no activity handles ACTION_CREATE_DOCUMENT: ${error.message}")
            } catch (error: RuntimeException) {
                enqueueFailure("cannot open the create-document dialog: ${error.message}")
            }
        }
    }

    private class PickImageAction(private val requestCode: Int) : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("pickImage called after the activity was destroyed")
                return
            }
            val intent: Intent
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent = Intent(ACTION_PICK_IMAGES)
            } else {
                intent = Intent(Intent.ACTION_GET_CONTENT)
                intent.addCategory(Intent.CATEGORY_OPENABLE)
                intent.type = MIME_IMAGE
            }
            try {
                try {
                    activity.startActivityForResult(intent, requestCode)
                } catch (error: ActivityNotFoundException) {
                    if (intent.action != ACTION_PICK_IMAGES) {
                        throw error
                    }

                    // Devices without the photo picker module still have the
                    // document picker; fall back to it.
                    val fallback = Intent(Intent.ACTION_GET_CONTENT).apply {
                        addCategory(Intent.CATEGORY_OPENABLE)
                        type = MIME_IMAGE
                    }
                    activity.startActivityForResult(fallback, requestCode)
                }
            } catch (error: ActivityNotFoundException) {
                enqueueFailure("no image picker is available: ${error.message}")
            } catch (error: RuntimeException) {
                enqueueFailure("cannot open the image picker: ${error.message}")
            }
        }
    }

    private class RequestPermissionsAction(
        private val permissions: Array<String>?,
        private val requestCode: Int
    ) : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("requestPermissions called after the activity was destroyed")
                return
            }
            if (permissions.isNullOrEmpty()) {
                enqueueFailure("requestPermissions called with no permission")
                return
            }
            try {
                activity.requestPermissions(permissions, requestCode)
            } catch (error: RuntimeException) {
                enqueueFailure("cannot request permissions: ${error.message}")
            }
        }
    }

    private class EnterPictureInPictureAction(
        private val numerator: Int,
        private val denominator: Int
    ) : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("enterPictureInPicture called after the activity was destroyed")
                return
            }
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                enqueueFailure("picture-in-picture requires API 26")
                return
            }
            try {
                activity.pipNumerator = numerator
                activity.pipDenominator = denominator

                val builder = PictureInPictureParams.Builder()
                    .setAspectRatio(Rational(numerator, denominator))

                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    builder.setAutoEnterEnabled(true)
                }

                if (!activity.enterPictureInPictureMode(builder.build())) {
                    enqueueFailure("the system rejected the picture-in-picture request")
                }
            } catch (error: IllegalArgumentException) {
                enqueueFailure("invalid picture-in-picture aspect ratio: ${error.message}")
            } catch (error: RuntimeException) {
                enqueueFailure("cannot enter picture-in-picture: ${error.message}")
            }
        }
    }

    private class SetPictureInPictureActionsAction(
        private val actionIds: IntArray?,
        private val actionLabels: Array<String?>?
    ) : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure(
                    "setPictureInPictureActions called after the activity was destroyed"
                )
                return
            }
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                enqueueFailure("picture-in-picture requires API 26")
                return
            }

            val ids = actionIds ?: IntArray(0)
            val count = ids.size

            if (actionLabels == null || actionLabels.size != count) {
                enqueueFailure("picture-in-picture action ids and labels differ in length")
                return
            }

            try {
                val actions = ArrayList<RemoteAction>(count)

                for (index in 0 until count) {
                    val label = requireNotNull(actionLabels[index]) {
                        "picture-in-picture action label $index is null"
                    }
                    actions.add(
                        createPictureInPictureAction(
                            activity,
                            ids[index],
                            label
                        )
                    )
                }

                val params = PictureInPictureParams.Builder()
                    .setAspectRatio(
                        Rational(
                            maxOf(1, activity.pipNumerator),
                            maxOf(1, activity.pipDenominator)
                        )
                    )
                    .setActions(actions)
                    .build()
                activity.setPictureInPictureParams(params)
            } catch (error: IllegalArgumentException) {
                enqueueFailure("invalid picture-in-picture parameter: ${error.message}")
            } catch (error: RuntimeException) {
                enqueueFailure("cannot update the picture-in-picture actions: ${error.message}")
            }
        }

        private fun createPictureInPictureAction(
            activity: IcedActivity,
            actionId: Int,
            label: String
        ): RemoteAction {
            val intent = Intent(activity, ActionReceiver::class.java)
                .setAction(ActionReceiver.ACTION_NOTIFICATION_ACTION)
                .setData(Uri.parse("iced-pip://action/$actionId"))
                .putExtra(ActionReceiver.EXTRA_ACTION_ID, actionId)

            val pendingIntent = android.app.PendingIntent.getBroadcast(
                activity,
                actionId,
                intent,
                PENDING_INTENT_FLAGS
            )

            val icon = Icon.createWithResource(ANDROID_RESOURCE_PACKAGE, ANDROID_ICON_RESOURCE)

            return RemoteAction(icon, label, label, pendingIntent)
        }
    }

    private class ExitPictureInPictureAction : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("exitPictureInPicture called after the activity was destroyed")
                return
            }
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                enqueueFailure("picture-in-picture requires API 26")
                return
            }
            if (!activity.isInPictureInPictureMode) {
                return
            }
            val intent = Intent(activity, IcedActivity::class.java)

            intent.addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
            try {
                activity.startActivity(intent)
            } catch (error: ActivityNotFoundException) {
                enqueueFailure("cannot return to fullscreen: ${error.message}")
            } catch (error: RuntimeException) {
                enqueueFailure("cannot exit picture-in-picture: ${error.message}")
            }
        }
    }

    private class OpenAppSettingsAction : Runnable {
        override fun run() {
            val activity = instance
            if (activity == null) {
                enqueueFailure("openAppSettings called after the activity was destroyed")
                return
            }
            val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
            intent.data = Uri.parse("package:${activity.packageName}")

            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            try {
                activity.startActivity(intent)
            } catch (error: ActivityNotFoundException) {
                enqueueFailure(
                    "no activity handles ACTION_APPLICATION_DETAILS_SETTINGS: " +
                        "${error.message}"
                )
            } catch (error: RuntimeException) {
                enqueueFailure("cannot open the app settings: ${error.message}")
            }
        }
    }

    // Separate class so android.window types load only on API 33+.
    private class BackCallback : OnBackInvokedCallback {
        override fun onBackInvoked() {
            dispatchBack()
        }
    }

    private object BackCallbackRegistrar {
        fun register(activity: IcedActivity) {
            val dispatcher: OnBackInvokedDispatcher = activity.onBackInvokedDispatcher
            dispatcher.registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                BackCallback()
            )
        }
    }
}
