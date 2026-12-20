plugins {
    id("com.android.application")
}

// A personal release signature is opt-in and read only from this local process
// environment. Nothing is stored in Gradle files or committed to the repository.
val personalKeystorePath = System.getenv("METACLEAN_KEYSTORE_PATH")
val personalKeystorePassword = System.getenv("METACLEAN_KEYSTORE_PASSWORD")
val personalKeyAlias = System.getenv("METACLEAN_KEY_ALIAS")
val personalKeyPassword = System.getenv("METACLEAN_KEY_PASSWORD")
val hasPersonalSigning = listOf(
    personalKeystorePath,
    personalKeystorePassword,
    personalKeyAlias,
    personalKeyPassword
).all { !it.isNullOrBlank() }

android {
    namespace = "com.oxborn3.metaclean"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.oxborn3.metaclean"
        minSdk = 26
        targetSdk = 36
        versionCode = 2
        versionName = "0.1.1"
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDir("src/main/jniLibs")
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }

    signingConfigs {
        if (hasPersonalSigning) {
            create("personal") {
                storeFile = file(requireNotNull(personalKeystorePath))
                storePassword = personalKeystorePassword
                keyAlias = personalKeyAlias
                keyPassword = personalKeyPassword
            }
        }
    }

    buildTypes {
        debug {
            isDebuggable = true
        }
        release {
            isDebuggable = false
            isMinifyEnabled = false
            // CI leaves this unset and performs package-only verification.
            // The local build scripts set the four METACLEAN_* variables when
            // the user explicitly chooses a personal signed release build.
            if (hasPersonalSigning) {
                signingConfig = signingConfigs.getByName("personal")
            }
        }
    }
}
