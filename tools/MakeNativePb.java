import com.android.bundle.Files.NativeLibraries;
import com.android.bundle.Files.TargetedNativeDirectory;
import com.android.bundle.Targeting.Abi;
import com.android.bundle.Targeting.Abi.AbiAlias;
import com.android.bundle.Targeting.NativeDirectoryTargeting;

import java.io.FileOutputStream;

/**
 * Writes the base module's native.pb from the native directories it contains.
 *
 * Without this file bundletool cannot target a native directory to an ABI, so it
 * puts every library in every generated APK: a device would download all ABIs
 * instead of the one it runs. The file is a protobuf message whose schema only
 * exists inside bundletool, so this program uses the generated classes from the
 * bundletool jar instead of re-encoding it by hand.
 *
 * Usage: MakeNativePb <output-path> <lib/abi>...
 * Example: MakeNativePb base/native.pb lib/arm64-v8a lib/x86_64
 */
public final class MakeNativePb {
    private MakeNativePb() {
    }

    /**
     * Writes native.pb for the directories given on the command line.
     *
     * @param args output path followed by one `lib/<abi>` directory per ABI
     * @throws Exception when the file cannot be written
     */
    public static void main(String[] args) throws Exception {
        if (args.length < 2) {
            throw new IllegalArgumentException(
                    "usage: MakeNativePb <output-path> <lib/abi>...");
        }

        NativeLibraries.Builder libraries = NativeLibraries.newBuilder();

        for (int index = 1; index < args.length; index++) {
            String directory = args[index];
            String abiName = directory.substring(directory.lastIndexOf('/') + 1);

            NativeDirectoryTargeting targeting = NativeDirectoryTargeting.newBuilder()
                    .setAbi(Abi.newBuilder().setAlias(aliasFor(abiName)))
                    .build();

            libraries.addDirectory(TargetedNativeDirectory.newBuilder()
                    .setPath(directory)
                    .setTargeting(targeting));
        }

        try (FileOutputStream out = new FileOutputStream(args[0])) {
            libraries.build().writeTo(out);
        }
    }

    /**
     * Maps a directory name to the ABI alias bundletool expects.
     *
     * @param abiName directory name, such as {@code arm64-v8a}
     * @return the matching alias
     */
    private static AbiAlias aliasFor(String abiName) {
        switch (abiName) {
            case "arm64-v8a":
                return AbiAlias.ARM64_V8A;
            case "armeabi-v7a":
                return AbiAlias.ARMEABI_V7A;
            case "x86":
                return AbiAlias.X86;
            case "x86_64":
                return AbiAlias.X86_64;
            default:
                throw new IllegalArgumentException(
                        "unsupported ABI directory: " + abiName);
        }
    }
}
