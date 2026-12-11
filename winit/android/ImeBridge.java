package rs.iced.ime;

/**
 * Runs native input-method work on the Android UI thread.
 */
public final class ImeBridge implements Runnable {
    private static final ImeBridge INSTANCE = new ImeBridge();

    private ImeBridge() {}

    public static Runnable runnable() {
        return INSTANCE;
    }

    @Override
    public void run() {
        nativeRun();
    }

    // Registered by winit/src/android/ime.rs; runs on the main thread.
    private static native void nativeRun();
}
