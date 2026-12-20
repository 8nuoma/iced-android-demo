@file:JvmName("UriAccess")

package rs.iced.files

import android.app.Activity
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.util.Log
import java.io.Closeable
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

private const val TAG = "icedUriAccess"

/** -1: the stream operation failed. */
const val RESULT_IO_ERROR: Int = -1

/** -2: the URI is unreadable or the app lacks its grant. */
const val RESULT_NO_ACCESS: Int = -2

private const val COPY_BUFFER_SIZE = 8 * 1024

/**
 * Copies SAF documents across JNI as scalars; failures are return codes, never exceptions.
 * Called from the Rust event-loop thread; no UI-thread hop is needed.
 */
fun readToFile(activity: Activity?, uri: String?, targetPath: String?): Long {
    if (activity == null || uri == null || targetPath == null) {
        Log.w(TAG, "readToFile called with a missing argument; returning $RESULT_NO_ACCESS")
        return RESULT_NO_ACCESS.toLong()
    }
    val parsed = parseUri(uri) ?: return RESULT_NO_ACCESS.toLong()
    val target = File(targetPath)
    val parent = target.parentFile
    if (parent != null && !parent.isDirectory && !parent.mkdirs()) {
        Log.w(
            TAG,
            "cannot create $parent for $targetPath; returning $RESULT_IO_ERROR"
        )
        return RESULT_IO_ERROR.toLong()
    }
    var input: InputStream? = null
    var output: OutputStream? = null
    try {
        input = activity.contentResolver.openInputStream(parsed)
        if (input == null) {
            Log.w(TAG, "the provider returned no stream for $uri; returning $RESULT_NO_ACCESS")
            return RESULT_NO_ACCESS.toLong()
        }
        output = FileOutputStream(target)
        val buffer = ByteArray(COPY_BUFFER_SIZE)
        var total = 0L
        while (true) {
            val read = input.read(buffer)
            if (read == -1) {
                break
            }
            output.write(buffer, 0, read)
            total += read
        }
        output.flush()
        return total
    } catch (error: SecurityException) {
        Log.w(TAG, "no read permission for $uri; returning $RESULT_NO_ACCESS", error)
        return RESULT_NO_ACCESS.toLong()
    } catch (error: IOException) {
        Log.w(TAG, "cannot copy $uri to $targetPath; returning $RESULT_IO_ERROR", error)
        return RESULT_IO_ERROR.toLong()
    } catch (error: RuntimeException) {
        Log.w(TAG, "unexpected failure copying $uri; returning $RESULT_IO_ERROR", error)
        return RESULT_IO_ERROR.toLong()
    } finally {
        closeQuietly(input, "input stream of $uri")
        closeQuietly(output, "output stream of $targetPath")
    }
}

fun writeBytes(activity: Activity?, uri: String?, data: ByteArray?): Long {
    if (activity == null || uri == null || data == null) {
        Log.w(TAG, "writeBytes called with a missing argument; returning $RESULT_NO_ACCESS")
        return RESULT_NO_ACCESS.toLong()
    }
    val parsed = parseUri(uri) ?: return RESULT_NO_ACCESS.toLong()
    var output: OutputStream? = null
    try {
        // "wt" truncates, so a shorter save does not leave the previous tail.
        output = activity.contentResolver.openOutputStream(parsed, "wt")
        if (output == null) {
            Log.w(TAG, "the provider returned no stream for $uri; returning $RESULT_NO_ACCESS")
            return RESULT_NO_ACCESS.toLong()
        }
        output.write(data)
        output.flush()
        return data.size.toLong()
    } catch (error: SecurityException) {
        Log.w(TAG, "no write permission for $uri; returning $RESULT_NO_ACCESS", error)
        return RESULT_NO_ACCESS.toLong()
    } catch (error: IOException) {
        Log.w(
            TAG,
            "cannot write ${data.size} bytes to $uri; returning $RESULT_IO_ERROR",
            error
        )
        return RESULT_IO_ERROR.toLong()
    } catch (error: RuntimeException) {
        Log.w(TAG, "unexpected failure writing $uri; returning $RESULT_IO_ERROR", error)
        return RESULT_IO_ERROR.toLong()
    } finally {
        closeQuietly(output, "output stream of $uri")
    }
}

fun displayName(activity: Activity?, uri: String?): String? {
    if (activity == null || uri == null) {
        Log.w(TAG, "displayName called with a missing argument; returning null")
        return null
    }
    val parsed = parseUri(uri) ?: return null
    var cursor: Cursor? = null
    try {
        cursor = activity.contentResolver.query(
            parsed,
            arrayOf(OpenableColumns.DISPLAY_NAME),
            null,
            null,
            null
        )
        if (cursor != null && cursor.moveToFirst()) {
            val index = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (index >= 0 && !cursor.isNull(index)) {
                val name = cursor.getString(index)
                if (!name.isNullOrEmpty()) {
                    return name
                }
            }
        }
    } catch (error: SecurityException) {
        Log.w(TAG, "no read permission for $uri; returning null", error)
        return null
    } catch (error: RuntimeException) {
        Log.w(TAG, "cannot query the display name of $uri; returning null", error)
        return null
    } finally {
        closeQuietly(cursor, "display-name cursor of $uri")
    }

    val fallback = parsed.lastPathSegment
    if (fallback.isNullOrEmpty()) {
        Log.w(TAG, "no display name and no path segment for $uri")
        return null
    }
    Log.w(
        TAG,
        "the provider reported no ${OpenableColumns.DISPLAY_NAME} for $uri; using $fallback"
    )
    return fallback
}

fun size(activity: Activity?, uri: String?): Long {
    if (activity == null || uri == null) {
        Log.w(TAG, "size called with a missing argument; returning $RESULT_NO_ACCESS")
        return RESULT_NO_ACCESS.toLong()
    }
    val parsed = parseUri(uri) ?: return RESULT_NO_ACCESS.toLong()
    var cursor: Cursor? = null
    try {
        cursor = activity.contentResolver.query(
            parsed,
            arrayOf(OpenableColumns.SIZE),
            null,
            null,
            null
        )
        if (cursor != null && cursor.moveToFirst()) {
            val index = cursor.getColumnIndex(OpenableColumns.SIZE)
            if (index >= 0 && !cursor.isNull(index)) {
                val reported = cursor.getLong(index)
                if (reported >= 0) {
                    return reported
                }
            }
        }
    } catch (error: SecurityException) {
        Log.w(TAG, "no read permission for $uri; returning $RESULT_NO_ACCESS", error)
        return RESULT_NO_ACCESS.toLong()
    } catch (error: RuntimeException) {
        Log.w(TAG, "cannot query the size of $uri; trying the descriptor", error)
    } finally {
        closeQuietly(cursor, "size cursor of $uri")
    }
    return sizeFromDescriptor(activity, parsed, uri)
}

private fun sizeFromDescriptor(activity: Activity, uri: Uri, text: String): Long {
    var descriptor: ParcelFileDescriptor? = null
    try {
        descriptor = activity.contentResolver.openFileDescriptor(uri, "r")
        if (descriptor == null) {
            Log.w(
                TAG,
                "the provider returned no descriptor for $text; returning $RESULT_NO_ACCESS"
            )
            return RESULT_NO_ACCESS.toLong()
        }
        val reported = descriptor.statSize
        if (reported >= 0) {
            return reported
        }
        Log.w(
            TAG,
            "the descriptor of $text reports no size; returning $RESULT_IO_ERROR"
        )
        return RESULT_IO_ERROR.toLong()
    } catch (error: SecurityException) {
        Log.w(TAG, "no read permission for $text; returning $RESULT_NO_ACCESS", error)
        return RESULT_NO_ACCESS.toLong()
    } catch (error: IOException) {
        Log.w(TAG, "cannot open $text; returning $RESULT_IO_ERROR", error)
        return RESULT_IO_ERROR.toLong()
    } catch (error: RuntimeException) {
        Log.w(TAG, "unexpected failure opening $text; returning $RESULT_IO_ERROR", error)
        return RESULT_IO_ERROR.toLong()
    } finally {
        closeQuietly(descriptor, "descriptor of $text")
    }
}

private fun parseUri(uri: String): Uri? = try {
    Uri.parse(uri)
} catch (error: RuntimeException) {
    Log.w(TAG, "not a parsable URI: $uri; returning $RESULT_NO_ACCESS", error)
    null
}

private fun closeQuietly(closeable: Closeable?, description: String) {
    if (closeable == null) {
        return
    }
    try {
        closeable.close()
    } catch (error: IOException) {
        Log.w(TAG, "cannot close the $description", error)
    }
}
