plugins {
    // AGP 9 compiles the Kotlin sources itself (built-in Kotlin); the
    // kotlin-android plugin must not be applied alongside it (Issue #429).
    id("com.android.application") version "9.5.3" apply false
}
