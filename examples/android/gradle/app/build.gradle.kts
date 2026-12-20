plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// The Gradle project lives at examples/android/gradle; the Rust workspace and
// the shared Kotlin sources are three levels up.
val repositoryRoot = rootProject.projectDir.parentFile.parentFile.parentFile

// The ABI this build targets; tools/build-gradle.ps1 passes the one it built.
val abi = providers.gradleProperty("abi").orElse("arm64-v8a").get()

// The ABI name the APK uses and the target triple cargo uses differ.
val profile = providers.gradleProperty("profile").orElse("release").get()

val rustTarget = when (abi) {
    "arm64-v8a" -> "aarch64-linux-android"
    "armeabi-v7a" -> "armv7-linux-androideabi"
    "x86_64" -> "x86_64-linux-android"
    else -> throw GradleException("unsupported ABI: $abi")
}

dependencies {
    // GameActivity is the modern Activity base class with native input and
    // appcompat compatibility; the Rust side enables the matching backend.
    implementation("androidx.games:games-activity:2.0.2")
    implementation("androidx.appcompat:appcompat:1.7.0")
}

android {
    namespace = "rs.iced.android_demo"
    compileSdk = 35
    System.getenv("ANDROID_NDK_HOME")?.let { ndkPath = it }

    defaultConfig {
        applicationId = "rs.iced.android_demo"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"

        ndk {
            abiFilters += abi
        }
    }

    sourceSets.getByName("main") {
        // One copy of the bridge sources serves both the Gradle build and the
        // legacy cargo-apk build.
        java.srcDirs(
            File(repositoryRoot, "winit/android/classes-src"),
            File(repositoryRoot, "winit/android/service"),
        )
        res.srcDirs(File(repositoryRoot, "examples/android/res"))
        manifest.srcFile("src/main/AndroidManifest.xml")
    }

    signingConfigs {
        create("release") {
            val store = System.getenv("ICED_KEYSTORE")

            if (store != null) {
                storeFile = file(store)
                storePassword = System.getenv("ICED_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ICED_KEY_ALIAS")
                keyPassword = System.getenv("ICED_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        getByName("release") {
            isMinifyEnabled = false

            if (System.getenv("ICED_KEYSTORE") != null) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    // The repository gate runs ktlint, detekt and the APK audit; the lint
    // distribution is not part of the offline build.
    lint {
        checkReleaseBuilds = false
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }
}

// Copies the Rust cdylib into the source set before AGP merges native
// libraries. The path is generated, so it stays out of version control.
val copyNativeLibrary = tasks.register<Copy>("copyNativeLibrary") {
    val library = File(
        repositoryRoot,
        "target/$rustTarget/$profile/libandroid_demo.so",
    )

    from(library)
    into(layout.projectDirectory.dir("src/main/jniLibs/$abi"))

    doFirst {
        if (!library.exists()) {
            throw GradleException(
                "missing $library; build it with tools/build-gradle.ps1",
            )
        }
    }
}

tasks.named("preBuild") {
    dependsOn(copyNativeLibrary)
}
