plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

val repoRoot: File = rootDir.parentFile
val rustJniDir = layout.buildDirectory.dir("rustJniLibs")
val ndkVersionName = "30.0.16248370"
val cargoHome = System.getenv("CARGO_HOME")?.let(::File)?.absoluteFile
    ?: File(System.getProperty("user.home"), ".cargo")
// rustup puts cargo in CARGO_HOME; a distro's rustup package puts it on PATH.
val cargo = System.getenv("CARGO")
    ?: cargoHome.resolve("bin/cargo").takeIf(File::exists)?.path
    ?: "cargo"
val inheritedRustFlags = System.getenv("CARGO_ENCODED_RUSTFLAGS")?.split('\u001f')
    ?: System.getenv("RUSTFLAGS").orEmpty().split(Regex("\\s+")).filter { it.isNotEmpty() }
// Rust includes source paths in panic messages, even in stripped release libraries.
val rustFlags = (inheritedRustFlags + listOf(
    "--remap-path-prefix=${repoRoot.absolutePath}=/massiveeq",
    "--remap-path-prefix=${cargoHome.absolutePath}=/cargo",
)).filter { it.isNotEmpty() }.joinToString("\u001f")

android {
    namespace = "io.github.massiveadam.massiveeq"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    ndkVersion = ndkVersionName

    defaultConfig {
        applicationId = "io.github.massiveadam.massiveeq"
        minSdk = 33
        targetSdk = 37
        versionCode = 18
        versionName = "0.3.0"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    buildTypes {
        release {
            // R8 shrinks and optimizes the release APK; see proguard-rules.pro
            // for the classes found by name.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    buildFeatures {
        aidl = true
        compose = true
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    // The Shizuku engine process loads the library by path, so keep it extracted.
    packaging { jniLibs { useLegacyPackaging = true } }

    sourceSets { getByName("main") { jniLibs.srcDir(rustJniDir.get().asFile) } }
}

val ndkDir = androidComponents.sdkComponents.sdkDirectory.get().asFile.resolve("ndk/$ndkVersionName")

val dependencyScript = projectDir.parentFile.resolve("native/build-deps.sh")
val nativeArchives = listOf("aarch64-linux-android", "x86_64-linux-android").flatMap { target ->
    listOf("sndfile", "samplerate").map { lib ->
        projectDir.parentFile.resolve("native/prefix/$target/lib/lib$lib.a")
    }
}

/** libsndfile and libsamplerate for each ABI, built once from pinned sources. */
val nativeDeps = tasks.register<Exec>("nativeDeps") {
    workingDir = projectDir.parentFile
    commandLine("native/build-deps.sh", "aarch64-linux-android", "x86_64-linux-android")
    environment("ANDROID_NDK_HOME", ndkDir.absolutePath)
    System.getenv("CMAKE")?.let { environment("CMAKE", it) }
    inputs.file(dependencyScript)
    inputs.property("ndkVersion", ndkVersionName)
    inputs.file(ndkDir.resolve("source.properties"))
    outputs.files(nativeArchives)
}

/** The Rust core, DSP and JNI bridge (crates/massiveeq-android). */
val cargoNdk = tasks.register<Exec>("cargoNdk") {
    dependsOn(nativeDeps)
    inputs.files(nativeArchives)
    inputs.file(dependencyScript)
    inputs.property("ndkVersion", ndkVersionName)
    inputs.file(ndkDir.resolve("source.properties"))
    // Rust reads the pinned toolchain from android/rust-toolchain.toml.
    workingDir = rootDir
    environment("ANDROID_NDK_HOME", ndkDir.absolutePath)
    environment("CARGO_ENCODED_RUSTFLAGS", rustFlags)
    commandLine(
        cargo, "ndk", "-t", "arm64-v8a", "-t", "x86_64", "-P", "31",
        "-o", rustJniDir.get().asFile.absolutePath,
        "build", "--release", "--locked", "-p", "massiveeq-android",
    )
    inputs.files(fileTree(repoRoot.resolve("crates")) { include("**/*.rs", "**/Cargo.toml") })
    inputs.files(repoRoot.resolve("Cargo.toml"), repoRoot.resolve("Cargo.lock"))
    inputs.file(rootDir.resolve("rust-toolchain.toml"))
    inputs.property("rustFlags", rustFlags)
    outputs.dir(rustJniDir)
}

tasks.named("preBuild") { dependsOn(cargoNdk) }

dependencies {
    testImplementation("junit:junit:4.13.2")
    val composeBom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(composeBom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("dev.rikka.shizuku:api:13.1.5")
    implementation("dev.rikka.shizuku:provider:13.1.5")
    implementation("org.lsposed.hiddenapibypass:hiddenapibypass:6.2")
}
