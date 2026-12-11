plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "net.projectflora.nativeoidc.sample"
    compileSdk = 35

    defaultConfig {
        applicationId = "net.projectflora.nativeoidc.sample"
        minSdk = 28
        targetSdk = 35
        versionCode = 1
        versionName = "1.0"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    // The published AAR from Maven Central. Override the version with
    // -PnativeOidcVersion=X.Y.Z, or consume a locally built AAR (for example
    // native/android's assembleRelease output) with -PnativeOidcAar=/path/to/aar.
    val nativeOidcVersion = (project.findProperty("nativeOidcVersion") as String?) ?: "0.11.0"
    val nativeOidcAar = project.findProperty("nativeOidcAar") as String?

    if (nativeOidcAar != null) {
        // A raw AAR has no dependency metadata, so declare the runtime
        // dependencies the AAR expects (see docs/kotlin-guide.md).
        implementation(files(nativeOidcAar))
        implementation("net.java.dev.jna:jna:5.12.0@aar")
        implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
        implementation("androidx.browser:browser:1.8.0")
    } else {
        implementation("net.project-flora.nativeoidc:native-oidc-android:$nativeOidcVersion")
    }
}
