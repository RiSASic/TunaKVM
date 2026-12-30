plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "org.tunakvm.bridge"
    compileSdk = 35
    buildFeatures { buildConfig = true }

    defaultConfig {
        applicationId = "org.tunakvm.bridge"
        minSdk = 26
        targetSdk = 35
        versionCode = 216
        versionName = "0.1.1"
    }

    flavorDimensions += "form"
    productFlavors {
        create("phone") {
            dimension = "form"
            manifestPlaceholders["appTitle"] = "TunaKVM"
            buildConfigField("boolean", "HD", "false")
        }
        create("hd") {
            dimension = "form"
            if (!providers.gradleProperty("legacyTabletId").isPresent) applicationIdSuffix = ".hd"
            manifestPlaceholders["appTitle"] = "TunaKVM HD"
            buildConfigField("boolean", "HD", "true")
        }
    }

    signingConfigs {
        create("release") {
            val ksPath = System.getenv("TUNAKVM_KEYSTORE_PATH")
            val ksPass = System.getenv("TUNAKVM_KEYSTORE_PASSWORD") ?: System.getenv("TUNAKVM_KS_PASS")
            val keyAliasEnv = System.getenv("TUNAKVM_KEY_ALIAS") ?: "tunakvm"
            val keyPassEnv = System.getenv("TUNAKVM_KEY_PASSWORD") ?: ksPass
            val ksFile = if (!ksPath.isNullOrBlank()) file(ksPath) else file("tunakvm-release.keystore")
            if (ksFile.exists() && !ksPass.isNullOrBlank()) {
                storeFile = ksFile
                storePassword = ksPass
                keyAlias = keyAliasEnv
                keyPassword = keyPassEnv
            }
        }
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".inputdebug"
            versionNameSuffix = "-input-debug"
        }
        release {
            isMinifyEnabled = false
            val releaseSign = signingConfigs.getByName("release")
            if (releaseSign.storeFile != null && !releaseSign.storePassword.isNullOrBlank()) {
                signingConfig = releaseSign

            }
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

dependencies {
    testImplementation(files(gradle.gradleHomeDir!!.resolve("lib/junit-4.13.2.jar"),gradle.gradleHomeDir!!.resolve("lib/hamcrest-core-1.3.jar")))
}
