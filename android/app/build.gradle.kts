// The Android shell around the Rust library. The library itself
// (libstoryfilm.so) is built by cargo-ndk into src/main/jniLibs before
// Gradle runs; see .github/workflows/ci.yml.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "app.storyfilm"
    compileSdk = 36
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "app.storyfilm"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        // arm64-v8a for phones. CI's emulator test passes
        // -PstoryfilmAbis=x86_64 to build for the x86_64 emulator.
        val abis = (project.findProperty("storyfilmAbis") as String?)
            ?.split(",")?.map { it.trim() } ?: listOf("arm64-v8a")
        ndk {
            abiFilters += abis
        }
    }

    buildTypes {
        debug {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        jniLibs {
            // Stored uncompressed and 16 KB aligned, as Android 15+ needs.
            useLegacyPackaging = false
        }
    }
}

kotlin {
    jvmToolchain(17)
}
