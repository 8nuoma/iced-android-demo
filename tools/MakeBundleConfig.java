import com.android.bundle.Config.Bundletool;
import com.android.bundle.Config.BundleConfig;

import java.io.FileOutputStream;

/**
 * Writes the minimal BundleConfig.pb that bundletool requires in an App Bundle.
 *
 * A bundle without this file is rejected before any other check runs, and the
 * file is a protobuf message whose schema only exists inside bundletool; using
 * the generated classes from the bundletool jar keeps the encoder in sync with
 * the validator instead of hand-rolling bytes that would silently drift.
 *
 * The program is compiled and run by `tools/build-aab.ps1`.
 */
public final class MakeBundleConfig {
    private MakeBundleConfig() {
    }

    /**
     * Writes the config to the path given as the only argument.
     *
     * @param args one path argument
     * @throws Exception when the file cannot be written
     */
    public static void main(String[] args) throws Exception {
        BundleConfig config = BundleConfig.newBuilder()
                .setBundletool(Bundletool.newBuilder().setVersion("1.17.2"))
                .build();

        try (FileOutputStream out = new FileOutputStream(args[0])) {
            config.writeTo(out);
        }
    }
}
