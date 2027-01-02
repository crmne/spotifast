plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

/** Narrow it while developing: -Pabis=x86_64 */
val abis = (findProperty("abis") as String? ?: "armeabi-v7a,arm64-v8a,x86_64").split(",")

android {
    namespace = "rocks.spotifast.tv"
    compileSdk = 36
    buildToolsVersion = "36.0.0"
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "rocks.spotifast.tv"
        // Fire OS 6 (2018 sticks) is Android 7.1.
        minSdk = 25
        targetSdk = 36
        versionCode = 1
        versionName = "0.19.0"
        ndk { abiFilters += abis }
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    signingConfigs {
        // A key of your own goes in ~/.gradle/gradle.properties; without one
        // the release build is signed with the debug key, for sideloading.
        create("release") {
            val store = findProperty("spotifastStore") as String?
            if (store != null) {
                storeFile = file(store)
                storePassword = findProperty("spotifastStorePassword") as String
                keyAlias = findProperty("spotifastKeyAlias") as String
                keyPassword = findProperty("spotifastKeyPassword") as String
            }
        }
    }
    buildTypes {
        debug { applicationIdSuffix = ".debug" }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName(
                if (findProperty("spotifastStore") != null) "release" else "debug",
            )
        }
    }
    sourceSets.getByName("main").jniLibs.directories.add("build/rustLibs")
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

val buildCore = tasks.register<Exec>("buildCore") {
    description = "Builds the Rust core for every packaged ABI."
    inputs.files(
        fileTree("../core") { exclude("target", "vendor") },
        fileTree("../../src") { include("**/*.rs") },
        "../build-core.sh",
    )
    inputs.property("abis", abis)
    outputs.dir("build/rustLibs")
    commandLine(listOf("../build-core.sh", file("build/rustLibs").path) + abis)
}
tasks.named("preBuild") { dependsOn(buildCore) }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.12.00"))
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.activity:activity-compose:1.12.0")
    testImplementation("junit:junit:4.13.2")
    // android.jar only stubs org.json for local tests.
    testImplementation("org.json:json:20250517")
}
