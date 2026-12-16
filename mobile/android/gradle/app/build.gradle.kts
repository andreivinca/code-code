// The app is a NativeActivity: gpui-mobile's Java helpers host the Rust library
// `libcode_code_android.so`, which `../build.sh` builds with cargo-ndk into
// build/jniLibs before Gradle runs.

plugins {
    id("com.android.application")
}

// gpui-mobile's crate folder; its Java helpers are compiled from there, not copied.
val gpuiMobile = file("../../gpui-mobile/src")

android {
    namespace = "dev.codecode.mobile"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.codecode.mobile"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.0.25"

        ndk {
            abiFilters += listOf("arm64-v8a")
        }

        manifestPlaceholders["nativeLibraryName"] = "code_code_android"
    }

    buildTypes {
        debug {
            isDebuggable = true
            isJniDebuggable = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") {
            jniLibs.directories += "build/jniLibs"
            java.directories += listOf("android/java", "packages/clipboard/java").map { File(gpuiMobile, it).path }
        }
    }
}

dependencies {
    implementation("androidx.core:core:1.12.0")
    implementation("androidx.core:core-splashscreen:1.0.1")
}
