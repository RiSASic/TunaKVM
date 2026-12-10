plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "org.tunakvm.bridge"
    compileSdk = 35

    defaultConfig {
        applicationId = "org.tunakvm.bridge"
        minSdk = 26
        targetSdk = 35
        versionCode = 200
        versionName = "2.0.0"
    }

    signingConfigs {
        create("release") {
            val ks = file("tunakvm-release.keystore")
            if (ks.exists()) {
                storeFile = ks
                storePassword = System.getenv("TUNAKVM_KS_PASS") ?: "tunakvm2026"
                keyAlias = "tunakvm"
                keyPassword = System.getenv("TUNAKVM_KS_PASS") ?: "tunakvm2026"
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }
}
