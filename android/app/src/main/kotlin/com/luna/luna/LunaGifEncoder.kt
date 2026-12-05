package com.luna.luna

import android.graphics.Bitmap
import androidx.core.graphics.createBitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import java.io.OutputStream
import java.io.File
import java.nio.charset.StandardCharsets

internal object LunaGifEncoder {
    private const val GIF_MAX_FRAME_SIDE_PX = 320
    private const val GIF_MAX_SPRITE_SIDE_PX = 1536

    fun decodeGifSprite(file: File): Bitmap {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        if (bounds.outWidth < 2 || bounds.outHeight < 2) {
            throw IllegalArgumentException("Invalid GIF sprite sheet dimensions.")
        }
        var sample = 1
        val longestSide = maxOf(bounds.outWidth, bounds.outHeight)
        while (longestSide / sample > GIF_MAX_SPRITE_SIDE_PX) {
            sample *= 2
        }
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        return BitmapFactory.decodeFile(file.absolutePath, options)
            ?: throw IllegalStateException("Failed to decode GIF sprite sheet.")
    }

    /**
     * Slices a 2x2 generated animation sprite sheet into 4 cleanly trimmed
     * frames and encodes a standards-compliant infinitely looping GIF89a.
     */
    fun encodeSpriteSheetToAnimatedGif(
        sprite: Bitmap,
        delayCentiseconds: Int,
        out: OutputStream
    ) {
        val halfW = sprite.width / 2
        val halfH = sprite.height / 2
        require(halfW > 0 && halfH > 0) { "Invalid decoded GIF sprite sheet dimensions." }
        val trimX = (halfW * 0.03f).toInt().coerceAtMost(halfW / 8)
        val trimY = (halfH * 0.03f).toInt().coerceAtMost(halfH / 8)
        val cellW = halfW - trimX * 2
        val cellH = halfH - trimY * 2

        val scale = minOf(1.0f, GIF_MAX_FRAME_SIDE_PX.toFloat() / maxOf(cellW, cellH))
        val frameW = (cellW * scale).toInt().coerceAtLeast(16)
        val frameH = (cellH * scale).toInt().coerceAtLeast(16)

        val quadrants = arrayOf(
            Pair(trimX, trimY),
            Pair(halfW + trimX, trimY),
            Pair(trimX, halfH + trimY),
            Pair(halfW + trimX, halfH + trimY)
        )

        // GIF89a Header
        out.write("GIF89a".toByteArray(StandardCharsets.US_ASCII))
        writeLe16(out, frameW)
        writeLe16(out, frameH)
        // Global Color Table Flag (1) + Color Resolution (7) + Sort (0) + Size (7 -> 256 colors)
        out.write(0xF7)
        out.write(0x00) // Background color index
        out.write(0x00) // Pixel aspect ratio

        // 256-color fixed web/smooth palette: 6x6x6 RGB cube (0..215) + 40 grayscale levels (216..255)
        for (r in 0 until 6) {
            for (g in 0 until 6) {
                for (b in 0 until 6) {
                    out.write((r * 255) / 5)
                    out.write((g * 255) / 5)
                    out.write((b * 255) / 5)
                }
            }
        }
        for (i in 0 until 40) {
            val v = (i * 255) / 39
            out.write(v)
            out.write(v)
            out.write(v)
        }

        // NETSCAPE2.0 Infinite Loop Application Extension
        out.write(byteArrayOf(0x21, 0xFF.toByte(), 0x0B))
        out.write("NETSCAPE2.0".toByteArray(StandardCharsets.US_ASCII))
        out.write(byteArrayOf(0x03, 0x01, 0x00, 0x00, 0x00))

        val pixels = IntArray(frameW * frameH)
        val indices = ByteArray(frameW * frameH)
        val lzwTable = IntArray(8192)

        val frame = createBitmap(frameW, frameH)
        val canvas = Canvas(frame)
        val paint = Paint(Paint.FILTER_BITMAP_FLAG)
        val dest = Rect(0, 0, frameW, frameH)
        val src = Rect()
        try {
            for ((qx, qy) in quadrants) {
                src.set(qx, qy, qx + cellW, qy + cellH)
                frame.eraseColor(0)
                canvas.drawBitmap(sprite, src, dest, paint)
                frame.getPixels(pixels, 0, frameW, 0, 0, frameW, frameH)
                for (i in pixels.indices) {
                    val argb = pixels[i]
                    val r = (argb ushr 16) and 0xFF
                    val g = (argb ushr 8) and 0xFF
                    val b = argb and 0xFF
                    // Use high-resolution grayscale ramp for near-neutral pixels.
                    val spread = maxOf(r, maxOf(g, b)) - minOf(r, minOf(g, b))
                    indices[i] = if (spread <= 10) {
                        val luma = (r * 77 + g * 150 + b * 29) ushr 8
                        (216 + (luma * 39 + 127) / 255).toByte()
                    } else {
                        val ri = (r * 5 + 127) / 255
                        val gi = (g * 5 + 127) / 255
                        val bi = (b * 5 + 127) / 255
                        (ri * 36 + gi * 6 + bi).toByte()
                    }
                }
                // Graphic Control Extension
                out.write(byteArrayOf(0x21, 0xF9.toByte(), 0x04, 0x04))
                writeLe16(out, delayCentiseconds)
                out.write(0x00) // transparent index (unused)
                out.write(0x00) // block terminator

                // Image Descriptor
                out.write(0x2C)
                writeLe16(out, 0)
                writeLe16(out, 0)
                writeLe16(out, frameW)
                writeLe16(out, frameH)
                out.write(0x00) // no local color table

                // LZW Image Data (minCodeSize = 8)
                writeGifLzw8(out, indices, lzwTable)
            }
        } finally {
            frame.recycle()
        }

        out.write(0x3B) // GIF Trailer
    }

    private fun writeLe16(out: OutputStream, value: Int) {
        out.write(value and 0xFF)
        out.write((value ushr 8) and 0xFF)
    }

    private fun writeGifLzw8(out: OutputStream, indices: ByteArray, table: IntArray) {
        val minCodeSize = 8
        val clearCode = 256
        val eoiCode = 257
        out.write(minCodeSize)

        val subBlock = ByteArray(255)
        var subLen = 0
        var bitBuf = 0
        var bitCount = 0

        fun flushSubBlock() {
            if (subLen > 0) {
                out.write(subLen)
                out.write(subBlock, 0, subLen)
                subLen = 0
            }
        }

        fun emitCode(code: Int, width: Int) {
            bitBuf = bitBuf or (code shl bitCount)
            bitCount += width
            while (bitCount >= 8) {
                subBlock[subLen++] = (bitBuf and 0xFF).toByte()
                bitBuf = bitBuf ushr 8
                bitCount -= 8
                if (subLen == 255) flushSubBlock()
            }
        }

        // Each slot packs a 20-bit prefix/pixel key and its 12-bit code.
        // Dictionary codes start at 258, so zero marks an unused slot.
        val slotMask = table.size - 1
        var nextCode = eoiCode + 1
        var codeWidth = minCodeSize + 1

        fun resetDict() {
            table.fill(0)
            nextCode = eoiCode + 1
            codeWidth = minCodeSize + 1
        }

        resetDict()
        emitCode(clearCode, codeWidth)
        if (indices.isNotEmpty()) {
            var prefix = indices[0].toInt() and 0xFF
            for (i in 1 until indices.size) {
                val k = indices[i].toInt() and 0xFF
                val key = (prefix shl 8) or k
                var slot = (key * 2654435761L).toInt() ushr 19
                var entry = table[slot]
                while (entry != 0 && entry ushr 12 != key) {
                    slot = (slot + 1) and slotMask
                    entry = table[slot]
                }
                if (entry != 0) {
                    prefix = entry and 4095
                } else {
                    emitCode(prefix, codeWidth)
                    if (nextCode < 4096) {
                        table[slot] = (key shl 12) or nextCode++
                        if (nextCode > (1 shl codeWidth) && codeWidth < 12) {
                            codeWidth++
                        }
                    } else {
                        emitCode(clearCode, codeWidth)
                        resetDict()
                    }
                    prefix = k
                }
            }
            emitCode(prefix, codeWidth)
        }
        emitCode(eoiCode, codeWidth)
        if (bitCount > 0) {
            subBlock[subLen++] = (bitBuf and 0xFF).toByte()
        }
        flushSubBlock()
        out.write(0x00) // sub-block terminator
    }

}
