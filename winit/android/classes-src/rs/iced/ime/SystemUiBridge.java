package rs.iced.ime;

import android.app.Activity;
import android.os.Build;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

/**
 * Applies window system-UI state on the Java main thread: {@link #configure} records it,
 * {@link #run} snapshots it under the same monitor.
 */
public final class SystemUiBridge implements Runnable {
    private static final SystemUiBridge INSTANCE = new SystemUiBridge();

    // Written by configure() on the native thread, read by run() on the main thread.
    private Activity activity;
    private boolean edgeToEdge;
    private boolean barsVisible = true;
    private boolean darkStatusBarIcons;

    private SystemUiBridge() {}

    public static Runnable runnable() {
        return INSTANCE;
    }

    public void configure(
        Activity activity,
        boolean edgeToEdge,
        boolean barsVisible,
        boolean darkStatusBarIcons
    ) {
        synchronized (this) {
            this.activity = activity;
            this.edgeToEdge = edgeToEdge;
            this.barsVisible = barsVisible;
            this.darkStatusBarIcons = darkStatusBarIcons;
        }
    }

    @Override
    public void run() {
        final Activity current;
        final boolean edgeToEdge;
        final boolean barsVisible;
        final boolean darkStatusBarIcons;

        synchronized (this) {
            current = activity;
            edgeToEdge = this.edgeToEdge;
            barsVisible = this.barsVisible;
            darkStatusBarIcons = this.darkStatusBarIcons;
        }

        if (current == null) {
            return;
        }

        Window window = current.getWindow();

        // Android 15 enforces edge-to-edge for apps targeting it; keep the
        // keyboard handling consistent with the insets the runtime reports.
        boolean effectiveEdgeToEdge =
            edgeToEdge || Build.VERSION.SDK_INT >= 35;

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            window.setDecorFitsSystemWindows(!effectiveEdgeToEdge);
        }

        // Window.setSoftInputMode() ORs non-zero adjust bits into the
        // existing attributes, so it cannot clear ADJUST_NOTHING again. Write
        // the full attributes instead; otherwise turning edge-to-edge off on
        // API 26-29 leaves the keyboard overlaying the content.
        WindowManager.LayoutParams attributes = window.getAttributes();

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            attributes.layoutInDisplayCutoutMode = effectiveEdgeToEdge
                ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT;
        }

        // API 26-29 only report the IME in the legacy window insets with
        // ADJUST_RESIZE; under ADJUST_NOTHING the keyboard overlays the
        // window without an inset. API 30+ reports the IME inset directly and
        // must not resize an edge-to-edge window.
        boolean resizeForIme =
            Build.VERSION.SDK_INT < 30 || !effectiveEdgeToEdge;
        attributes.softInputMode = resizeForIme
            ? WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
            : WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING;
        window.setAttributes(attributes);

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            applyWithInsetsController(window, barsVisible, darkStatusBarIcons);
        } else {
            applyWithLegacyFlags(
                window, edgeToEdge, barsVisible, darkStatusBarIcons
            );
        }
    }

    private void applyWithInsetsController(
        Window window,
        boolean barsVisible,
        boolean darkStatusBarIcons
    ) {
        WindowInsetsController controller = window.getInsetsController();

        // A window without a decor has no controller yet; the next applied state retries.
        if (controller == null) {
            return;
        }

        int systemBars = WindowInsets.Type.systemBars();

        if (barsVisible) {
            controller.show(systemBars);
        } else {
            controller.hide(systemBars);
        }

        controller.setSystemBarsBehavior(
            WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        );
        controller.setSystemBarsAppearance(
            darkStatusBarIcons
                ? WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                : 0,
            WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
        );
    }

    /**
     * API 26-29 path; the deprecated flags are the only control on the supported releases.
     */
    @SuppressWarnings("deprecation")
    private void applyWithLegacyFlags(
        Window window,
        boolean edgeToEdge,
        boolean barsVisible,
        boolean darkStatusBarIcons
    ) {
        // Preserve flags owned by other bridges, such as the dark navigation
        // bar icons. Only the bits this bridge manages are rewritten.
        int flags = window.getDecorView().getSystemUiVisibility();
        int owned = View.SYSTEM_UI_FLAG_LAYOUT_STABLE
            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
            | View.SYSTEM_UI_FLAG_FULLSCREEN
            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
            | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
            | View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;

        flags &= ~owned;

        if (edgeToEdge) {
            flags |= View.SYSTEM_UI_FLAG_LAYOUT_STABLE;
            flags |= View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
            flags |= View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN;
        }

        if (!barsVisible) {
            flags |= View.SYSTEM_UI_FLAG_FULLSCREEN;
            flags |= View.SYSTEM_UI_FLAG_HIDE_NAVIGATION;
            flags |= View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
        }

        if (darkStatusBarIcons) {
            flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
        }

        window.getDecorView().setSystemUiVisibility(flags);
    }
}
