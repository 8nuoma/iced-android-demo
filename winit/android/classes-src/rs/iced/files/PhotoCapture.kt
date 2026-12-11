@file:JvmName("PhotoCapture")

package rs.iced.files

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.provider.MediaStore
import android.util.Log
import java.io.File
import java.io.IOException

private const val TAG = "icedPhotoCapture"

/**
 * Starts the camera for a target under the [FileProvider] root.
 * Threading: called on the Rust event-loop thread; the start itself is posted to the UI thread.
 */
fun prepare(activity: Activity?, path: String?, request: Int): String? {
    if (activity == null) {
        Log.w(TAG, "prepare called without an activity; no camera request was posted")
        return null
    }
    if (path == null || path.isEmpty()) {
        Log.w(TAG, "prepare called without a target path; no camera request was posted")
        return null
    }
    val authority = FileProvider.installedAuthority()
    if (authority == null) {
        Log.w(TAG, "rs.iced.files.FileProvider is not attached; declare it in the manifest")
        return null
    }
    val cacheDirectory = activity.cacheDir
    if (cacheDirectory == null) {
        Log.w(TAG, "the app reports no cache directory; no camera request was posted")
        return null
    }
    val shared = File(cacheDirectory, FileProvider.SHARED_DIRECTORY)
    if (!shared.isDirectory && !shared.mkdirs()) {
        Log.w(TAG, "cannot create $shared; no camera request was posted")
        return null
    }
    val target = File(path)
    if (!isDirectChild(target, shared)) {
        Log.w(
            TAG,
            "$path is not a direct child of the FileProvider root $shared; " +
                "no camera request was posted"
        )
        return null
    }
    val output: Uri = try {
        Uri.Builder()
            .scheme(ContentResolver.SCHEME_CONTENT)
            .authority(authority)
            .appendPath(target.name)
            .build()
    } catch (error: RuntimeException) {
        Log.w(TAG, "cannot build the output URI for $path", error)
        return null
    }
    val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE)
    intent.putExtra(MediaStore.EXTRA_OUTPUT, output)

    // Camera apps open EXTRA_OUTPUT read-write, so both grants are required.
    intent.addFlags(
        Intent.FLAG_GRANT_READ_URI_PERMISSION or
            Intent.FLAG_GRANT_WRITE_URI_PERMISSION
    )
    activity.runOnUiThread(CameraLaunch(activity, intent, request))
    return output.toString()
}

/** Canonicalizes to block `..` traversal; the URI carries only the last path segment. */
private fun isDirectChild(target: File, root: File): Boolean {
    val parent = target.parentFile ?: return false
    return try {
        parent.canonicalPath == root.canonicalPath
    } catch (error: IOException) {
        Log.w(TAG, "cannot canonicalize $target", error)
        false
    }
}

// Named class, not a lambda: the DEX build verifies the class list.
private class CameraLaunch(
    private val activity: Activity,
    private val intent: Intent,
    private val request: Int
) : Runnable {
    override fun run() {
        try {
            activity.startActivityForResult(intent, request)
        } catch (error: ActivityNotFoundException) {
            Log.w(TAG, "no camera activity handles ACTION_IMAGE_CAPTURE: ${error.message}")
        } catch (error: RuntimeException) {
            Log.w(TAG, "cannot start the camera intent: ${error.message}", error)
        }
    }
}
