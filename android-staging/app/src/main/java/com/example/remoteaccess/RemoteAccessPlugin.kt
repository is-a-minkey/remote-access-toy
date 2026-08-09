package com.example.remoteaccess

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.util.Base64
import androidx.core.content.ContextCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class StartCaptureArgs {
    var jpegQuality: Int = 60
}

/**
 * NOTE ON CONFIDENCE: this file is the least-verified part of the whole
 * project. The overall shape (a @TauriPlugin class, @Command entry points,
 * @ActivityCallback for the MediaProjection consent round-trip, and
 * `trigger()` to push frame events to the webview) matches Tauri's
 * documented mobile-plugin pattern, but it was written from documentation
 * only -- there was no Android toolchain available to compile or run it
 * against. Cross-check the @ActivityCallback signature and
 * `startActivityForResult` call against Tauri's current official plugin
 * examples (e.g. the barcode-scanner or biometric plugins, which do the
 * same consent-flow dance) before relying on it.
 */
@TauriPlugin
class RemoteAccessPlugin(private val activity: Activity) : Plugin(activity) {

    private var jpegQuality: Int = 60

    init {
        ScreenCaptureService.onFrame = { bytes ->
            val payload = JSObject()
            payload.put("data", Base64.encodeToString(bytes, Base64.NO_WRAP))
            trigger("mobile-frame", payload)
        }
    }

    @Command
    fun startCapture(invoke: Invoke) {
        val args = invoke.parseArgs(StartCaptureArgs::class.java)
        jpegQuality = args.jpegQuality

        // This is the one-time-per-session system consent dialog --
        // Android requires it fresh every time (a cached/replayed Intent
        // is rejected as of Android 14), so there is no way for this app
        // to skip it, which is exactly the point.
        val manager =
            activity.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        startActivityForResult(invoke, manager.createScreenCaptureIntent(), "handleCaptureConsent")
    }

    @ActivityCallback
    fun handleCaptureConsent(invoke: Invoke, result: androidx.activity.result.ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK || result.data == null) {
            invoke.reject("Screen capture permission was denied")
            return
        }

        var reportedW = 0
        var reportedH = 0
        ScreenCaptureService.onSize = { w, h -> reportedW = w; reportedH = h }

        val serviceIntent = Intent(activity, ScreenCaptureService::class.java).apply {
            putExtra(ScreenCaptureService.EXTRA_RESULT_CODE, result.resultCode)
            putExtra(ScreenCaptureService.EXTRA_RESULT_DATA, result.data)
            putExtra(ScreenCaptureService.EXTRA_JPEG_QUALITY, jpegQuality)
        }
        ContextCompat.startForegroundService(activity, serviceIntent)

        val metrics = activity.resources.displayMetrics
        val ret = JSObject()
        ret.put("screenW", if (reportedW > 0) reportedW else metrics.widthPixels)
        ret.put("screenH", if (reportedH > 0) reportedH else metrics.heightPixels)
        invoke.resolve(ret)
    }

    @Command
    fun stopCapture(invoke: Invoke) {
        activity.stopService(Intent(activity, ScreenCaptureService::class.java))
        invoke.resolve()
    }
}
