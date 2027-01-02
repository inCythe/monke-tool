plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "com.monke.tool"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.monke.tool"
        minSdk = 26
        targetSdk = 34
        versionCode = 98
        versionName = "0.15.10"
        val visualJobs = providers.gradleProperty("visualJobsPrototype").orNull == "true"
        val renderPrototype = visualJobs || providers.gradleProperty("renderAdapterPrototype").orNull == "true"
        if (renderPrototype) versionName = versionName + if (visualJobs) "-visual-jobs-prototype" else "-render-prototype"
        buildConfigField("boolean", "RENDER_ADAPTER_PROTOTYPE", "true")
        ndk { abiFilters += listOf("arm64-v8a") }
    }

    buildTypes {
        // What is published. Android runs a debuggable app much slower: it leaves
        // out most optimisation and checks every call into Compose.
        debug {
            isDebuggable = false
        }
        release {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }

    buildFeatures { compose = true; buildConfig = true }
    packaging { jniLibs { useLegacyPackaging = false } }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2024.10.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")
    implementation("com.android.tools.build:apksig:8.7.3")
    testImplementation("junit:junit:4.13.2")
}
