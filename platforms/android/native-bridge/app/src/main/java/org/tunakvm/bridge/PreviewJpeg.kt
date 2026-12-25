package org.tunakvm.bridge

import android.graphics.Bitmap
import java.io.ByteArrayOutputStream

/** Run only on the encoder worker. Detailed scenes must not end the session. */
internal fun Bitmap.previewJpeg(): ByteArray {
    val out = ByteArrayOutputStream()
    for (quality in intArrayOf(72, 50, 28)) {
        out.reset()
        if (compress(Bitmap.CompressFormat.JPEG, quality, out) && out.size() <= 98304)
            return out.toByteArray()
    }
    val small = Bitmap.createScaledBitmap(this, (width / 2).coerceAtLeast(1), (height / 2).coerceAtLeast(1), true)
    try {
        out.reset()
        check(small.compress(Bitmap.CompressFormat.JPEG, 45, out) && out.size() <= 98304)
        return out.toByteArray()
    } finally {
        if (small !== this) small.recycle()
    }
}
