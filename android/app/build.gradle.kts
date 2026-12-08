plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

val repoRoot: File = rootDir.parentFile
val rustJniDir = layout.buildDirectory.dir("rustJniLibs")
val ndkVersionName = "30.0.16248370"
val cargo = System.getenv("CARGO") ?: "${System.getProperty("user.home")}/.cargo/bin/cargo"

android {
    namespace = "io.github.massiveadam.massiveeq"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    ndkVersion = ndkVersionName

    defaultConfig {
        applicationId = "io.github.massiveadam.massiveeq"
        minSdk = 33
        targetSdk = 37
        versionCode = 2
        versionName = "0.1.1"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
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

/** libsndfile and libsamplerate for each ABI, built once from pinned sources. */
val nativeDeps = tasks.register<Exec>("nativeDeps") {
    workingDir = projectDir.parentFile
    commandLine("native/build-deps.sh", "aarch64-linux-android", "x86_64-linux-android")
    environment("ANDROID_NDK_HOME", ndkDir.absolutePath)
    System.getenv("CMAKE")?.let { environment("CMAKE", it) }
    onlyIf {
        listOf("aarch64-linux-android", "x86_64-linux-android").any {
            !projectDir.parentFile.resolve("native/prefix/$it/lib/libsndfile.a").exists()
        }
    }
}

/** The Rust core, DSP and JNI bridge (crates/massiveeq-android). */
val cargoNdk = tasks.register<Exec>("cargoNdk") {
    dependsOn(nativeDeps)
    workingDir = repoRoot
    environment("ANDROID_NDK_HOME", ndkDir.absolutePath)
    commandLine(
        cargo, "ndk", "-t", "arm64-v8a", "-t", "x86_64", "-P", "31",
        "-o", rustJniDir.get().asFile.absolutePath,
        "build", "--release", "--locked", "-p", "massiveeq-android",
    )
    inputs.files(fileTree(repoRoot.resolve("crates")) { include("**/*.rs", "**/Cargo.toml") })
    inputs.file(repoRoot.resolve("Cargo.lock"))
    outputs.dir(rustJniDir)
}

tasks.named("preBuild") { dependsOn(cargoNdk) }

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(composeBom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("dev.rikka.shizuku:api:13.1.5")
    implementation("dev.rikka.shizuku:provider:13.1.5")
    implementation("org.lsposed.hiddenapibypass:hiddenapibypass:6.2")
}
