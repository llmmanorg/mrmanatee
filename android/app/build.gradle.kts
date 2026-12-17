import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// The Rust library is built for these ABIs. Override with -PrustAbis=arm64-v8a,x86_64.
val rustAbis = (findProperty("rustAbis") as String? ?: "arm64-v8a").split(",")
val rustLibs = layout.buildDirectory.get().asFile.resolve("rustJniLibs")

android {
    compileSdk = 35
    namespace = "org.llmman.mrmanatee"
    defaultConfig {
        applicationId = "org.llmman.mrmanatee"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += rustAbis }
    }
    sourceSets["main"].jniLibs.srcDir(rustLibs)
    buildTypes {
        getByName("release") {
            isMinifyEnabled = false
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    packaging {
        jniLibs.useLegacyPackaging = false
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_17
    }
}

// cargo-ndk builds mrmanatee-mobile (the same server and logic as the
// desktop program) and puts the shared libraries where Gradle packages them.
val cargoNdk = tasks.register<Exec>("cargoNdk") {
    workingDir = rootProject.projectDir.parentFile
    val args = mutableListOf("cargo", "ndk", "--platform", "26")
    rustAbis.forEach { args += listOf("-t", it) }
    args += listOf("-o", rustLibs.absolutePath, "build", "--release", "-p", "mrmanatee-mobile")
    commandLine(args)
}

tasks.matching { it.name.matches(Regex("merge.*JniLibFolders")) }.configureEach {
    dependsOn(cargoNdk)
}
