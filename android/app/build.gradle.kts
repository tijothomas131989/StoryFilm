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
        minSdk = 28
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

    // Sign with the permanent debug key (secret STORYFILM_DEBUG_KEYSTORE),
    // so every APK installs over the last one. CI sets the path; without it
    // Gradle's own debug key is used.
    signingConfigs {
        getByName("debug") {
            val keystore = System.getenv("STORYFILM_KEYSTORE_FILE")
            if (keystore != null && file(keystore).exists()) {
                storeFile = file(keystore)
                storePassword = "android"
                keyAlias = "androiddebugkey"
                keyPassword = "android"
            }
        }
    }

    buildTypes {
        debug {
            // Shrinks the Kotlin code from 2.4 MB (see proguard-rules.pro).
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName("debug")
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
