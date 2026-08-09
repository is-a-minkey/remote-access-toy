package com.example.remoteaccess

import android.accessibilityservice.AccessibilityService
import android.view.accessibility.AccessibilityEvent

/**
 * Scaffolding only. This class is registered and satisfies Android's
 * requirements for an accessibility service (see
 * res/xml/accessibility_service_config.xml and the manifest entry in
 * AndroidManifest-additions.xml), but deliberately does NOT dispatch
 * gestures from remote network commands.
 *
 * Why: unlike UAC on Windows or TCC on macOS, Android does not re-prompt
 * per action once an accessibility service is granted -- there's no
 * per-gesture consent backstop past the one-time enable step, and that
 * one-time step is also the single most common mechanism in real Android
 * banking-trojan and device-takeover malware (AccessibilityService +
 * dispatchGesture, driven by a remote command channel -- which is
 * mechanically what this class would become if wired up). See the
 * README's Android section for the full reasoning and for what a
 * responsible version of this would need before it's worth adding:
 * roughly, a session-scoped local toggle on top of the OS grant, a
 * non-dismissible on-screen indicator while gestures can be injected, and
 * realistically a Play Store listing that's been through Google's
 * accessibility-usage review, since that's the difference between "a
 * tool" and "a tool with no plausible distribution path other than
 * sideloading onto someone else's phone."
 *
 * If you decide to build that layer: `dispatchGesture(GestureDescription,
 * GestureResultCallback?, Handler?)` is the real API (Android's own
 * accessibility-service docs have a worked example), and the natural spot
 * to call it from is here, driven by a new command on
 * RemoteAccessPlugin.kt rather than directly from this service.
 */
class RemoteAccessAccessibilityService : AccessibilityService() {

    override fun onServiceConnected() {
        super.onServiceConnected()
        // Intentionally empty. Nothing needs to happen just because the
        // service was granted -- it does nothing until (if ever) gesture
        // dispatch is deliberately added.
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // Intentionally empty. This build does not read screen content --
        // remote *viewing* goes through MediaProjection (ScreenCaptureService),
        // not accessibility-tree scraping.
    }

    override fun onInterrupt() {
        // Required override; nothing to clean up.
    }
}
