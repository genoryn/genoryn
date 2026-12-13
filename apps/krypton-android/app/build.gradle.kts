plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

val workspaceManifest = rootDir.resolve("../../Cargo.toml").readText()
val releaseVersion = Regex("(?m)^version = \"([0-9]+\\.[0-9]+\\.[0-9]+)\"")
    .find(workspaceManifest)?.groupValues?.get(1) ?: error("Workspace version missing")
val parts = releaseVersion.split('.').map(String::toInt)
val instrumentationBuildType = providers.gradleProperty("androidTestBuildType").orElse("debug").get()
require(instrumentationBuildType in setOf("debug", "preview")) { "Android instrumentation is limited to debug or preview builds" }

android {
    namespace = "io.genoryn.wallet"
    compileSdk = 36
    testBuildType = instrumentationBuildType
    defaultConfig {
        applicationId = "io.genoryn.wallet"
        minSdk = 28
        targetSdk = 36
        versionCode = parts[0] * 1_000_000 + parts[1] * 1_000 + parts[2]
        versionName = releaseVersion
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    flavorDimensions += "distribution"
    productFlavors {
        create("direct") {
            dimension = "distribution"
            buildConfigField("String", "DISTRIBUTION", "\"direct\"")
        }
        create("play") {
            dimension = "distribution"
            buildConfigField("String", "DISTRIBUTION", "\"play\"")
        }
    }
    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
            buildConfigField("String", "WALLET_NETWORK", "\"devnet\"")
            buildConfigField("boolean", "QA_SCREENSHOTS", if (providers.gradleProperty("qaScreenshots").orNull == "true") "true" else "false")
        }
        create("preview") {
            initWith(getByName("debug"))
            applicationIdSuffix = ".preview"
            versionNameSuffix = ""
            isDebuggable = true
            matchingFallbacks += "debug"
            buildConfigField("String", "WALLET_NETWORK", "\"mainnet\"")
            buildConfigField("boolean", "QA_SCREENSHOTS", "true")
        }
        release {
            buildConfigField("String", "WALLET_NETWORK", "\"mainnet\"")
            buildConfigField("boolean", "QA_SCREENSHOTS", "false")
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { compose = true; buildConfig = true }
    packaging { resources.excludes += setOf("META-INF/AL2.0", "META-INF/LGPL2.1") }
    lint { abortOnError = true; checkReleaseBuilds = true }
}

dependencies {
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.compose.ui:ui:1.7.6")
    implementation("androidx.compose.foundation:foundation:1.7.6")
    implementation("androidx.compose.material3:material3:1.3.1")
    implementation("androidx.compose.ui:ui-tooling-preview:1.7.6")
    debugImplementation("androidx.compose.ui:ui-tooling:1.7.6")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    implementation("com.google.zxing:core:3.5.3")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
}
