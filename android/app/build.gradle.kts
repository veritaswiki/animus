plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

android {
    namespace = "wiki.veritas.animus"
    compileSdk = 35

    defaultConfig {
        applicationId = "wiki.veritas.animus"
        minSdk = 26
        targetSdk = 35
        versionCode = 600
        versionName = "0.7.0"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        vectorDrawables {
            useSupportLibrary = true
        }
    }

    flavorDimensions += "channel"
    productFlavors {
        create("stable") {
            dimension = "channel"
            applicationId = "wiki.veritas.animus"
            resValue("string", "app_name", "Animus")
            buildConfigField("String", "ANIMUS_CHANNEL", "\"stable\"")
            buildConfigField("String", "DEFAULT_ENDPOINT_URL", "\"https://app.animus.wiki\"")
        }
        create("dev") {
            dimension = "channel"
            applicationId = "wiki.veritas.animus.dev"
            versionNameSuffix = "-dev"
            resValue("string", "app_name", "Animus Dev")
            buildConfigField("String", "ANIMUS_CHANNEL", "\"dev\"")
            buildConfigField("String", "DEFAULT_ENDPOINT_URL", "\"http://127.0.0.1:17421\"")
        }
    }

    signingConfigs {
        val keystorePath = System.getenv("ANIMUS_KEYSTORE_PATH")
        if (!keystorePath.isNullOrBlank() && file(keystorePath).exists()) {
            create("release") {
                storeFile = file(keystorePath)
                storePassword = System.getenv("ANIMUS_KEYSTORE_PASSWORD") ?: ""
                keyAlias = System.getenv("ANIMUS_KEY_ALIAS") ?: "animus-release"
                keyPassword = System.getenv("ANIMUS_KEY_PASSWORD") ?: ""
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            val releaseSigning = signingConfigs.findByName("release")
            val allowDebugSign = (findProperty("allowDebugSign") as? String)?.equals("true", ignoreCase = true) == true
            if (releaseSigning != null) {
                signingConfig = releaseSigning
            } else if (allowDebugSign) {
                signingConfig = signingConfigs.getByName("debug")
            }
        }
        debug {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    lint {
        abortOnError = true
        checkReleaseBuilds = false
        warningsAsErrors = false
        disable += setOf(
            "GradleDependency",
            "NewerVersionAvailable",
            "ObsoleteLintCustomCheck",
        )
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.datastore.preferences)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)

    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.okhttp)
    implementation(libs.okhttp.sse)

    debugImplementation(libs.androidx.compose.ui.tooling)

    testImplementation(libs.junit)
    testImplementation(libs.kotlin.test)
    testImplementation(libs.kotlinx.coroutines.test)
}
