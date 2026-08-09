package com.example.remoteaccess

import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.Image
import android.media.ImageReader
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.IBinder
import android.util.DisplayMetrics
import android.view.WindowManager
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import java.io.ByteArrayOutputStream

/**
 * Foreground service holding the MediaProjection/VirtualDisplay/ImageReader
 * for the lifetime of a capture session. Android *requires* this to be a
 * foreground service with a persistent notification for `mediaProjection`
 * -- see the manifest additions in this folder -- which is a genuinely
 * useful property here too: there is no way to run this without a
 * permanent, user-visible "your screen is being shared" notification while
 * it's active.
 *
 * NOT independently compiled or run anywhere in producing this file --
 * written against documented APIs only. The row-stride/padding handling in
 * `imageToJpeg` in particular is the fiddliest part of this API and is
 * worth testing against a couple of real devices (padding behavior can
 * vary by GPU/vendor).
 */
class ScreenCaptureService : Service() {

    companion object {
        const val CHANNEL_ID = "remote_access_capture"
        const val NOTIFICATION_ID = 1
        const val EXTRA_RESULT_CODE = "resultCode"
        const val EXTRA_RESULT_DATA = "resultData"
        const val EXTRA_JPEG_QUALITY = "jpegQuality"

        // Simple callback hooks rather than a full event bus -- there's
        // only ever one capture session active at a time in this app.
        // Set by RemoteAccessPlugin before starting the service.
        var onFrame: ((ByteArray) -> Unit)? = null
        var onSize: ((Int, Int) -> Unit)? = null
    }

    private var mediaProjection: MediaProjection? = null
    private var virtualDisplay: VirtualDisplay? = null
    private var imageReader: ImageReader? = null
    private var jpegQuality: Int = 60

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val resultCode = intent?.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED)
            ?: Activity.RESULT_CANCELED
        val resultData = intent?.getParcelableExtra<Intent>(EXTRA_RESULT_DATA)
        jpegQuality = intent?.getIntExtra(EXTRA_JPEG_QUALITY, 60) ?: 60

        startForegroundWithNotification()

        if (resultCode != Activity.RESULT_OK || resultData == null) {
            stopSelf()
            return START_NOT_STICKY
        }

        val projectionManager =
            getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        val projection = projectionManager.getMediaProjection(resultCode, resultData)
        mediaProjection = projection

        val metrics = DisplayMetrics()
        @Suppress("DEPRECATION")
        (getSystemService(Context.WINDOW_SERVICE) as WindowManager).defaultDisplay
            .getRealMetrics(metrics)
        val width = metrics.widthPixels
        val height = metrics.heightPixels
        val density = metrics.densityDpi
        onSize?.invoke(width, height)

        val reader = ImageReader.newInstance(width, height, PixelFormat.RGBA_8888, 2)
        imageReader = reader

        virtualDisplay = projection.createVirtualDisplay(
            "remote-access-capture",
            width, height, density,
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
            reader.surface, null, null
        )

        reader.setOnImageAvailableListener({ imgReader ->
            val image = imgReader.acquireLatestImage() ?: return@setOnImageAvailableListener
            try {
                onFrame?.invoke(imageToJpeg(image, width, height, jpegQuality))
            } finally {
                image.close()
            }
        }, null)

        return START_STICKY
    }

    /** RGBA_8888 rows from ImageReader are often padded to a GPU-friendly
     * stride, so width*4 != rowStride in general -- crop it back down
     * before encoding or the JPEG comes out sheared. */
    private fun imageToJpeg(image: Image, width: Int, height: Int, quality: Int): ByteArray {
        val plane = image.planes[0]
        val pixelStride = plane.pixelStride
        val rowStride = plane.rowStride
        val rowPadding = rowStride - pixelStride * width
        val paddedWidth = width + rowPadding / pixelStride

        val raw = Bitmap.createBitmap(paddedWidth, height, Bitmap.Config.ARGB_8888)
        raw.copyPixelsFromBuffer(plane.buffer)
        val cropped = if (rowPadding == 0) raw else Bitmap.createBitmap(raw, 0, 0, width, height)

        val out = ByteArrayOutputStream()
        cropped.compress(Bitmap.CompressFormat.JPEG, quality, out)
        if (cropped !== raw) raw.recycle()
        cropped.recycle()
        return out.toByteArray()
    }

    private fun startForegroundWithNotification() {
        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "Remote access", NotificationManager.IMPORTANCE_LOW)
            )
        }
        val notification = NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("Remote access session active")
            .setContentText("Your screen is being shared.")
            .setSmallIcon(android.R.drawable.ic_menu_view)
            .setOngoing(true)
            .build()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            ServiceCompat.startForeground(
                this, NOTIFICATION_ID, notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    override fun onDestroy() {
        virtualDisplay?.release()
        imageReader?.close()
        mediaProjection?.stop()
        onFrame = null
        onSize = null
        super.onDestroy()
    }
}
