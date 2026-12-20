package rs.iced.ime;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.view.Window;
import android.view.WindowManager;

/**
 * Platform actions for Rust. Activity/Window work is queued for the main thread;
 * calls that only reach a system service run on the caller's thread.
 */
public final class PlatformBridge implements Runnable {
    // Values match ActivityInfo.SCREEN_ORIENTATION_*.
    public static final int ORIENTATION_UNSPECIFIED = -1;

    public static final int ORIENTATION_LANDSCAPE = 0;

    public static final int ORIENTATION_PORTRAIT = 1;

    private static final int RESULT_OK = 0;

    private static final int RESULT_NO_ACTIVITY = -1;

    private static final int RESULT_SERVICE_UNAVAILABLE = -2;

    private static final int RESULT_NOTIFICATIONS_DISABLED = -7;

    // Sentinel for "no orientation change pending".
    private static final int NO_PENDING_ORIENTATION = Integer.MIN_VALUE;

    private static final PlatformBridge INSTANCE = new PlatformBridge();
    private static final String CHANNEL_ID = "rs.iced.platform";
    private static final String CHANNEL_NAME = "iced";

    // Pending state is written under the instance monitor and snapshotted by run().
    private Activity activity;
    private int pendingOrientation = NO_PENDING_ORIENTATION;
    private boolean pendingKeepScreenOn;
    private boolean keepScreenOnPending;
    private String[] pendingPermissions;

    private PlatformBridge() {}

    public static Runnable runnable() {
        return INSTANCE;
    }

    public void attach(Activity activity) {
        synchronized (this) {
            this.activity = activity;
        }
    }

    public void setOrientation(int orientation) {
        synchronized (this) {
            pendingOrientation = orientation;
        }
    }

    public void configureKeepScreenOn(boolean enabled) {
        synchronized (this) {
            pendingKeepScreenOn = enabled;
            keepScreenOnPending = true;
        }
    }

    public void requestPermissions(String[] permissions) {
        synchronized (this) {
            pendingPermissions = permissions;
        }
    }

    // Latest request per kind wins; an overwritten request is dropped.
    @Override
    public void run() {
        final Activity current;
        final int orientation;
        final boolean keepScreenOn;
        final boolean keepScreenOnRequested;
        final String[] permissions;

        synchronized (this) {
            current = activity;

            if (current == null) {
                return;
            }

            orientation = pendingOrientation;
            pendingOrientation = NO_PENDING_ORIENTATION;
            keepScreenOn = pendingKeepScreenOn;
            keepScreenOnRequested = keepScreenOnPending;
            keepScreenOnPending = false;
            permissions = pendingPermissions;
            pendingPermissions = null;
        }

        if (orientation != NO_PENDING_ORIENTATION) {
            current.setRequestedOrientation(orientation);
        }

        if (keepScreenOnRequested) {
            Window window = current.getWindow();
            int flag = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON;

            if (keepScreenOn) {
                window.addFlags(flag);
            } else {
                window.clearFlags(flag);
            }
        }

        if (permissions != null) {
            current.requestPermissions(permissions, 0);
        }
    }

    public int vibrate(long milliseconds) {
        Activity current = currentActivity();

        if (current == null) {
            return RESULT_NO_ACTIVITY;
        }

        Vibrator vibrator = current.getSystemService(Vibrator.class);

        if (vibrator == null || !vibrator.hasVibrator()) {
            return RESULT_SERVICE_UNAVAILABLE;
        }

        vibrator.vibrate(
            VibrationEffect.createOneShot(
                milliseconds, VibrationEffect.DEFAULT_AMPLITUDE
            )
        );

        return RESULT_OK;
    }

    // Android 13+ hides the notification unless POST_NOTIFICATIONS is granted.
    public int notify(int id, String title, String text) {
        Activity current = currentActivity();

        if (current == null) {
            return RESULT_NO_ACTIVITY;
        }

        NotificationManager manager =
            (NotificationManager) current.getSystemService(
                Context.NOTIFICATION_SERVICE
            );

        if (manager == null) {
            return RESULT_SERVICE_UNAVAILABLE;
        }

        if (!manager.areNotificationsEnabled()) {
            return RESULT_NOTIFICATIONS_DISABLED;
        }

        manager.createNotificationChannel(
            new NotificationChannel(
                CHANNEL_ID, CHANNEL_NAME, NotificationManager.IMPORTANCE_DEFAULT
            )
        );

        Notification notification = new Notification.Builder(current, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle(title)
            .setContentText(text)
            .setAutoCancel(true)
            .build();

        manager.notify(id, notification);

        return RESULT_OK;
    }

    public void cancel(int id) {
        Activity current = currentActivity();

        if (current == null) {
            return;
        }

        NotificationManager manager =
            (NotificationManager) current.getSystemService(
                Context.NOTIFICATION_SERVICE
            );

        if (manager != null) {
            manager.cancel(id);
        }
    }

    public boolean hasPermission(String permission) {
        Activity current = currentActivity();

        if (current == null) {
            return false;
        }

        return current.checkSelfPermission(permission)
            == PackageManager.PERMISSION_GRANTED;
    }

    public String launchIntentData() {
        Activity current = currentActivity();

        if (current == null) {
            return null;
        }

        Intent intent = current.getIntent();

        if (intent == null) {
            return null;
        }

        Uri data = intent.getData();

        return data != null ? data.toString() : intent.getAction();
    }

    private Activity currentActivity() {
        synchronized (this) {
            return activity;
        }
    }
}
