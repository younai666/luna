package com.luna.luna

import android.graphics.Bitmap
import android.graphics.Matrix
import android.graphics.Rect
import android.media.ExifInterface
import java.io.File

internal object LunaImageExif {
    fun readOrientation(file: File): Int = try {
        ExifInterface(file.absolutePath).getAttributeInt(
            ExifInterface.TAG_ORIENTATION,
            ExifInterface.ORIENTATION_NORMAL
        )
    } catch (_: Throwable) {
        ExifInterface.ORIENTATION_NORMAL
    }

    fun needsTransform(orientation: Int): Boolean =
        orientation != ExifInterface.ORIENTATION_UNDEFINED &&
            orientation != ExifInterface.ORIENTATION_NORMAL

    fun swapsAxes(orientation: Int): Boolean = when (orientation) {
        ExifInterface.ORIENTATION_ROTATE_90,
        ExifInterface.ORIENTATION_ROTATE_270,
        ExifInterface.ORIENTATION_TRANSPOSE,
        ExifInterface.ORIENTATION_TRANSVERSE -> true
        else -> false
    }

    /**
     * Returns an upright copy when EXIF requests rotation/flip and recycles [source];
     * returns [source] unchanged when no transform is needed.
     */
    fun applyOrientation(source: Bitmap, orientation: Int): Bitmap {
        if (!needsTransform(orientation)) return source
        val matrix = Matrix()
        when (orientation) {
            ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> matrix.setScale(-1f, 1f)
            ExifInterface.ORIENTATION_ROTATE_180 -> matrix.setRotate(180f)
            ExifInterface.ORIENTATION_FLIP_VERTICAL -> {
                matrix.setRotate(180f)
                matrix.postScale(-1f, 1f)
            }
            ExifInterface.ORIENTATION_TRANSPOSE -> {
                matrix.setRotate(90f)
                matrix.postScale(-1f, 1f)
            }
            ExifInterface.ORIENTATION_ROTATE_90 -> matrix.setRotate(90f)
            ExifInterface.ORIENTATION_TRANSVERSE -> {
                matrix.setRotate(-90f)
                matrix.postScale(-1f, 1f)
            }
            ExifInterface.ORIENTATION_ROTATE_270 -> matrix.setRotate(-90f)
            else -> return source
        }
        val transformed = Bitmap.createBitmap(
            source, 0, 0, source.width, source.height, matrix, true
        )
        if (transformed !== source && !source.isRecycled) {
            source.recycle()
        }
        return transformed
    }

    /** Maps a slice rect in upright display coordinates back to raw sensor coordinates. */
    fun toRawRegion(upright: Rect, rawW: Int, rawH: Int, orientation: Int): Rect {
        val l = upright.left
        val t = upright.top
        val r = upright.right
        val b = upright.bottom
        val raw = when (orientation) {
            ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> Rect(rawW - r, t, rawW - l, b)
            ExifInterface.ORIENTATION_FLIP_VERTICAL -> Rect(l, rawH - b, r, rawH - t)
            ExifInterface.ORIENTATION_ROTATE_180 -> Rect(rawW - r, rawH - b, rawW - l, rawH - t)
            ExifInterface.ORIENTATION_ROTATE_90 -> Rect(t, rawH - r, b, rawH - l)
            ExifInterface.ORIENTATION_ROTATE_270 -> Rect(rawW - b, l, rawW - t, r)
            ExifInterface.ORIENTATION_TRANSPOSE -> Rect(t, l, b, r)
            ExifInterface.ORIENTATION_TRANSVERSE -> Rect(rawW - b, rawH - r, rawW - t, rawH - l)
            else -> Rect(l, t, r, b)
        }
        raw.left = raw.left.coerceIn(0, rawW)
        raw.right = raw.right.coerceIn(raw.left, rawW)
        raw.top = raw.top.coerceIn(0, rawH)
        raw.bottom = raw.bottom.coerceIn(raw.top, rawH)
        return raw
    }
}
