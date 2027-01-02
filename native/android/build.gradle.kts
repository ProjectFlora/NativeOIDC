import org.gradle.plugins.signing.Sign

plugins {
    // AGP 9 compiles the Kotlin sources itself (built-in Kotlin); the
    // kotlin-android plugin must not be applied alongside it (Issue #429).
    id("com.android.library") version "9.5.3"
    id("com.vanniktech.maven.publish") version "0.37.0"
    // Kotlin unit-test coverage (Issue #433): Kover instruments the JVM
    // unit-test run and the CI job renders its JaCoCo XML report with
    // koverXmlReportDebug. It needs no Kotlin plugin of its own; built-in
    // Kotlin works (AGP 9 support: Kover 0.9.4+).
    id("org.jetbrains.kotlinx.kover") version "0.9.11"
    // The published API reference (Issue #507); applied only on request, below.
    id("org.jetbrains.dokka") version "2.3.1" apply false
}

val repositoryRoot = rootDir.resolve("../..").canonicalFile
// Release runs pass -PreleaseVersion=X.Y.Z. The SNAPSHOT fallback is rejected by
// Maven Central, so a publish without an explicit version cannot succeed.
val releaseVersion = providers.gradleProperty("releaseVersion").getOrElse("0.0.0-SNAPSHOT")
val generatedBindings = layout.buildDirectory.dir("generated/uniffi")
val androidRustLibraries = layout.buildDirectory.dir("generated/rust/jniLibs")
val generateUniFfiBindings by tasks.registering(Exec::class) {
    workingDir(repositoryRoot)
    commandLine(
        "bash",
        repositoryRoot.resolve("scripts/generate-bindings.sh").absolutePath,
        generatedBindings.get().asFile.absolutePath,
    )
    inputs.files(
        repositoryRoot.resolve("Cargo.toml"),
        repositoryRoot.resolve("Cargo.lock"),
        repositoryRoot.resolve("scripts/generate-bindings.sh"),
        fileTree(repositoryRoot.resolve("src")),
    )
    outputs.dir(generatedBindings)
}

// The Rust libraries and the standard library notices both come from the
// active toolchain, so a different Rust version must rebuild both together.
val rustToolchain = providers.exec {
    workingDir(repositoryRoot)
    commandLine("rustc", "--version", "--verbose")
}.standardOutput.asText

val buildAndroidRustLibraries by tasks.registering(Exec::class) {
    workingDir(repositoryRoot)
    commandLine(
        "bash",
        repositoryRoot.resolve("scripts/check-android-targets.sh").absolutePath,
        androidRustLibraries.get().asFile.absolutePath,
    )
    inputs.files(
        repositoryRoot.resolve("Cargo.toml"),
        repositoryRoot.resolve("Cargo.lock"),
        repositoryRoot.resolve("scripts/check-android-targets.sh"),
        fileTree(repositoryRoot.resolve("src")),
    )
    inputs.property("rustToolchain", rustToolchain)
    outputs.dir(androidRustLibraries)
}

// License notices for the release AAR, in classes.jar under a path of their
// own so they do not collide with other libraries' META-INF/LICENSE in apps.
// Only release builds ship them, so debug builds do not need cargo-about.
// The standard library notices come from the Rust toolchain running this
// build, which is also the one that builds the Rust libraries.
val generatedLicenses = layout.buildDirectory.dir("generated/licenses")
val generateLicenseNotices by tasks.registering(Exec::class) {
    val noticeDir = generatedLicenses.map { it.dir("META-INF/native-oidc").asFile }
    workingDir(repositoryRoot)
    commandLine(
        "bash",
        repositoryRoot.resolve("scripts/generate-third-party-licenses.sh").absolutePath,
        noticeDir.get().resolve("THIRD_PARTY_LICENSES.txt").absolutePath,
    )
    inputs.files(
        repositoryRoot.resolve("Cargo.toml"),
        repositoryRoot.resolve("Cargo.lock"),
        repositoryRoot.resolve("LICENSE"),
        repositoryRoot.resolve("about.toml"),
        repositoryRoot.resolve("about.hbs"),
        repositoryRoot.resolve("scripts/generate-third-party-licenses.sh"),
    )
    inputs.property("rustToolchain", rustToolchain)
    outputs.dir(generatedLicenses)
    doLast {
        repositoryRoot.resolve("LICENSE").copyTo(noticeDir.get().resolve("LICENSE"), overwrite = true)
    }
}

android {
    namespace = "net.projectflora.nativeoidc"
    compileSdk = 35

    defaultConfig {
        minSdk = 28
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    // The generated UniFFI bindings are Kotlin sources. With built-in Kotlin
    // they belong to the kotlin source set, not the java one (Issue #429).
    // AGP 9 rejects Provider arguments here, so the directory is resolved
    // eagerly; the generateUniFfiBindings task dependency is wired through
    // preBuild below, not inferred from this source directory.
    val generatedBindingSources: org.gradle.api.file.Directory =
        generatedBindings.map { it.dir("kotlin") }.get()
    sourceSets.getByName("main").kotlin.srcDir(generatedBindingSources)
    // The same AGP 9 restriction applies here; both task dependencies are
    // wired through tasks.configureEach below, not inferred from these
    // source directories.
    sourceSets.getByName("main").jniLibs.srcDir(androidRustLibraries.get())
    sourceSets.getByName("release").resources.srcDir(generatedLicenses.get())

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    // Emulator-test coverage (Issue #471): -PandroidTestCoverage makes AGP
    // instrument the debug classes with JaCoCo for the connected tests, and
    // createDebugAndroidTestCoverageReport writes their JaCoCo XML report.
    // Opt-in per Gradle invocation: only the CI emulator steps pass it, so
    // the Kover unit-test run, local builds, and the release AAR never use
    // offline-instrumented classes.
    if (providers.gradleProperty("androidTestCoverage").isPresent) {
        buildTypes.getByName("debug").enableAndroidTestCoverage = true
    }
}

// Kotlin unit-test coverage (Issue #433): the generated UniFFI bindings
// (package uniffi.native_oidc, under build/generated/uniffi/kotlin) are
// generated code, not adapter code: they are excluded from every report.
// So are the debug source set's flow-test activities (Issue #471): they are
// test scaffolding for the emulator tests, not adapter code.
// The debug variant's XML report has a fixed path, so the CI artifact and
// Codecov upload steps reference it; the debug variant is the one whose
// unit tests CI runs (testDebugUnitTest).
kover {
    reports {
        filters {
            excludes {
                packages("uniffi.native_oidc")
                classes("net.projectflora.nativeoidc.Android*FlowTestActivity*")
            }
        }
        variant("debug") {
            xml {
                xmlFile = layout.buildDirectory
                    .file("reports/kover/kotlin-unit-coverage.xml")
                    .get().asFile
            }
        }
    }
}

tasks.named("preBuild").configure {
    dependsOn(generateUniFfiBindings)
}

tasks.configureEach {
    if (name == "mergeDebugJniLibFolders" || name == "mergeReleaseJniLibFolders") {
        dependsOn(buildAndroidRustLibraries)
    }
    // AGP does not infer this dependency from the resources source directory.
    // AGP 9 replaced processReleaseJavaRes with a compress/merge pipeline
    // (Issue #429): compressReleaseJavaRes reads the source-set resource
    // directories and packages them into the variant's Java resources, so it
    // is the task the notices must be generated before.
    if (name == "compressReleaseJavaRes") {
        dependsOn(generateLicenseNotices)
    }
    // The published sources and javadoc jars read the generated bindings.
    if (name == "sourceReleaseJar" || name.startsWith("javaDocRelease")) {
        dependsOn(generateUniFfiBindings)
    }
}

// The Maven Central publication of a release adopts the AAR already attached
// to the GitHub Release (-PadoptedAar=<path>) instead of building a new one,
// so both channels ship the same bytes and a resumed publication needs no
// rebuild (Issue #180). The caller excludes the AAR build with
// -x bundleReleaseAar, and Gradle then also drops the tasks only that build
// needs: the Rust NDK builds and the license notices. The adopted file is
// copied to the path the AAR build would have written, so the publication,
// the hashes in its module metadata, and its signature all describe the
// adopted bytes.
val adoptedAar = providers.gradleProperty("adoptedAar").orNull?.let { file(it) }
if (adoptedAar != null) {
    val adoptReleaseAar by tasks.registering {
        inputs.file(adoptedAar)
        doLast {
            val bundle = tasks.getByName("bundleReleaseAar") as Zip
            adoptedAar.copyTo(bundle.archiveFile.get().asFile, overwrite = true)
        }
    }
    val publicationTask = Regex("^(generateMetadataFileFor.+Publication|sign.+Publication|publish.+PublicationTo.+)$")
    tasks.configureEach {
        if (publicationTask.matches(name)) {
            dependsOn(adoptReleaseAar)
        }
    }
    gradle.taskGraph.whenReady {
        val built = listOf("bundleReleaseAar", "buildAndroidRustLibraries", "generateLicenseNotices")
            .filter { name -> allTasks.any { it.project == project && it.name == name } }
        check(built.isEmpty()) {
            "-PadoptedAar must replace the AAR build, but the task graph still runs $built; " +
                "exclude it with -x bundleReleaseAar"
        }
    }
}

// Release runs stage the signed Maven Central bundle in a file repository
// (-PcentralBundleRepository=<dir>). Publishing to it writes the .md5 and
// .sha1 checksums Central requires next to every published file; it writes
// none for the .asc signatures the signing plugin adds, so
// scripts/check-android-maven-bundle.sh generates the missing signature
// checksum sidecars before it validates the bundle.
providers.gradleProperty("centralBundleRepository").orNull?.let { directory ->
    extensions.configure<PublishingExtension>("publishing") {
        repositories {
            maven {
                name = "centralBundle"
                url = uri(file(directory))
            }
        }
    }
}

// The Kotlin API reference of the documentation site (Issue #507,
// docs/api-references.md): -PapiReference dokkaGeneratePublicationHtml writes
// it to build/dokka/html. Opt-in, because the Maven publish plugin builds the
// javadoc jar from Dokka when it finds that plugin: a normal or release build
// never applies it, so the published jar stays the one AGP generates.
if (providers.gradleProperty("apiReference").isPresent) {
    apply(plugin = "org.jetbrains.dokka")
    extensions.configure<org.jetbrains.dokka.gradle.DokkaExtension>("dokka") {
        moduleName.set("native-oidc-android")
        dokkaSourceSets.configureEach {
            // Only the published variant; debug adds test activities.
            suppress.set(name != "release")
            // Dokka hides sources under build/generated by default, which
            // would leave out the UniFFI API (package uniffi.native_oidc).
            suppressGeneratedFiles.set(false)
        }
    }
    tasks.matching { it.name.startsWith("dokkaGenerate") }.configureEach {
        dependsOn(generateUniFfiBindings)
    }
}

dependencies {
    api("net.java.dev.jna:jna:5.12.0@aar")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("androidx.browser:browser:1.8.0")

    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.uiautomator:uiautomator:2.3.0")

    testImplementation("junit:junit:4.13.2")
}

mavenPublishing {
    coordinates("net.project-flora.nativeoidc", "native-oidc-android", releaseVersion)
    publishToMavenCentral()
    // The release workflow supplies the key as ORG_GRADLE_PROJECT_signingInMemoryKey.
    // Without it (local builds, CI checks) publications are left unsigned;
    // Maven Central rejects unsigned uploads.
    if (providers.gradleProperty("signingInMemoryKey").isPresent) {
        signAllPublications()
    }

    pom {
        name.set("NativeOIDC Android")
        description.set("Android adapter and UniFFI Kotlin bindings for NativeOIDC, a Rust OAuth 2.0 and OpenID Connect client for native apps. NativeOIDC is an independent project by ProjectFlora. It is not affiliated with, endorsed by, or sponsored by the OpenID Foundation or the AppAuth projects (AppAuth-iOS, AppAuth-Android). OpenID is a trademark of the OpenID Foundation.")
        url.set("https://github.com/ProjectFlora/NativeOIDC")
        licenses {
            license {
                name.set("The Apache License, Version 2.0")
                url.set("https://www.apache.org/licenses/LICENSE-2.0.txt")
                distribution.set("repo")
            }
        }
        developers {
            developer {
                id.set("projectflora")
                name.set("ProjectFlora")
                url.set("https://github.com/ProjectFlora")
            }
        }
        scm {
            url.set("https://github.com/ProjectFlora/NativeOIDC")
            connection.set("scm:git:https://github.com/ProjectFlora/NativeOIDC.git")
            developerConnection.set("scm:git:ssh://git@github.com/ProjectFlora/NativeOIDC.git")
        }
    }
}

// Gradle's signing plugin signs with the bcpg jar in the Gradle
// distribution, whose armor "Version:" header still carries Bouncy
// Castle's unreplaced release-name placeholder ("Version: BCPG
// v@RELEASE_NAME@", Issue #169). Armor headers are comments outside the
// signed data, so the build drops the header from every generated
// signature: the published .asc then never carries a build-system
// leftover, whatever the Gradle or bcpg version. The publish tasks deploy
// the .asc files after the sign tasks and compute their checksums from the
// cleaned bytes, so no checksum adjustment is needed. Files without a
// "Version:" header are left byte-identical.
fun File.dropArmorVersionHeader() {
    val text = readText()
    val newline = if (text.contains("\r\n")) "\r\n" else "\n"
    var inHeader = false
    var changed = false
    val lines = text.split('\n').map { line ->
        val content = line.trimEnd('\r')
        if (content.startsWith("-----BEGIN PGP")) {
            inHeader = true
        } else if (inHeader && content.isEmpty()) {
            inHeader = false
        }
        if (inHeader && content.startsWith("Version:")) {
            changed = true
            null
        } else {
            content
        }
    }.filterNotNull()
    if (changed) {
        writeText(lines.joinToString(newline))
    }
}

tasks.withType(Sign::class.java).configureEach {
    doLast {
        signatures.forEach { signature ->
            val asc = signature.file
            if (asc.exists()) {
                asc.dropArmorVersionHeader()
            }
        }
    }
}
