package rs.iced.files

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.content.pm.ProviderInfo
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.util.Log
import android.webkit.MimeTypeMap
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException

/**
 * Serves `getCacheDir()/shared` as `content://` without AndroidX or an app `R` class.
 * The framework may call these members from any binder thread.
 */
class FileProvider : ContentProvider() {
    companion object {
        private const val TAG = "icedFileProvider"

        const val SHARED_DIRECTORY = "shared"

        private const val DEFAULT_MIME_TYPE = "application/octet-stream"

        // Written by the binder thread in attachInfo, read from the native thread.
        @Volatile
        private var authority: String? = null

        @JvmStatic
        fun installedAuthority(): String? = authority
    }

    private var root: File? = null

    private var rootPath: String? = null

    // super stores the context that onCreate reads.
    override fun attachInfo(context: Context?, providerInfo: ProviderInfo?) {
        super.attachInfo(context, providerInfo)
        val attached = providerInfo?.authority
        authority = attached
        Log.i(TAG, "attached for authority $attached")
    }

    override fun onCreate(): Boolean {
        val current = context
        if (current == null) {
            Log.w(TAG, "onCreate without a context; every request will fail")
            return true
        }
        val cacheDirectory = current.cacheDir
        if (cacheDirectory == null) {
            Log.w(TAG, "the app reports no cache directory; every request will fail")
            return true
        }
        val directory = File(cacheDirectory, SHARED_DIRECTORY)
        if (!directory.isDirectory && !directory.mkdirs()) {
            Log.w(TAG, "cannot create $directory")
        }
        root = directory
        rootPath = try {
            directory.canonicalPath
        } catch (error: IOException) {
            Log.w(TAG, "cannot canonicalize $directory", error)
            null
        }
        return true
    }

    override fun query(
        uri: Uri,
        projection: Array<String>?,
        selection: String?,
        selectionArgs: Array<String>?,
        sortOrder: String?
    ): Cursor? {
        val file = resolve(uri, "query") ?: return null
        val columns = if (projection == null || projection.isEmpty()) {
            arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        } else {
            projection
        }
        val cursor = MatrixCursor(columns, 1)
        val row = cursor.newRow()
        for (column in columns) {
            when (column) {
                OpenableColumns.DISPLAY_NAME -> row.add(file.name)
                OpenableColumns.SIZE -> row.add(file.length())

                else -> row.add(null)
            }
        }
        return cursor
    }

    override fun getType(uri: Uri): String? {
        val file = resolve(uri, "getType") ?: return null
        val extension = extensionOf(file.name)
        if (extension.isNotEmpty()) {
            val mime = MimeTypeMap.getSingleton()
                .getMimeTypeFromExtension(extension.lowercase())
            if (mime != null) {
                return mime
            }
        }
        return DEFAULT_MIME_TYPE
    }

    @Throws(FileNotFoundException::class)
    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val file = resolve(uri, "openFile")
            ?: throw FileNotFoundException("not under $rootPath: $uri")
        val flags = ParcelFileDescriptor.parseMode(mode)
        return ParcelFileDescriptor.open(file, flags)
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? =
        throw UnsupportedOperationException(
            "rs.iced.files.FileProvider is read/write by path, not by row"
        )

    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<String>?): Int =
        throw UnsupportedOperationException(
            "rs.iced.files.FileProvider is read/write by path, not by row"
        )

    override fun update(
        uri: Uri,
        values: ContentValues?,
        selection: String?,
        selectionArgs: Array<String>?
    ): Int = throw UnsupportedOperationException(
        "rs.iced.files.FileProvider is read/write by path, not by row"
    )

    /**
     * Rejects paths outside the root: the URI arrives from another app, so `..` or a symlink
     * must not reach private files. Canonicalization runs first; the prefix keeps the separator.
     */
    private fun resolve(uri: Uri?, operation: String): File? {
        val root = this.root
        val rootPath = this.rootPath
        if (root == null || rootPath == null) {
            Log.w(TAG, "$operation before the provider root was usable: $uri")
            return null
        }
        if (uri == null) {
            Log.w(TAG, "$operation called without a URI")
            return null
        }
        val expectedAuthority = authority
        if (expectedAuthority != null && expectedAuthority != uri.authority) {
            Log.w(TAG, "$operation rejected foreign authority ${uri.authority}")
            return null
        }
        val path = uri.path
        if (path.isNullOrEmpty() || path == "/") {
            Log.w(TAG, "$operation rejected a URI without a file name: $uri")
            return null
        }

        val relative = if (path.startsWith("/")) path.substring(1) else path
        val candidate = File(root, relative)
        return try {
            val candidatePath = candidate.canonicalPath
            if (candidatePath != rootPath &&
                !candidatePath.startsWith(rootPath + File.separator)
            ) {
                Log.w(TAG, "$operation rejected a path outside $rootPath: $candidatePath")
                return null
            }
            candidate
        } catch (error: IOException) {
            Log.w(TAG, "$operation cannot canonicalize $candidate", error)
            null
        }
    }

    /** Not `MimeTypeMap.getFileExtensionFromUrl`: it rejects names like `my photo.jpg`. */
    private fun extensionOf(name: String): String {
        val dot = name.lastIndexOf('.')
        if (dot < 0 || dot == name.length - 1) {
            return ""
        }
        return name.substring(dot + 1)
    }
}
