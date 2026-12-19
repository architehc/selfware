plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "design.selfware.substrate"
    compileSdk = 35

    defaultConfig {
        applicationId = "design.selfware.substrate"
        // API 29+ (Android 10+); on-device SpeechRecognizer is guarded at API 31+ with 16 kHz local PCM fallback on API 29-30.
        minSdk = 29
        targetSdk = 35
        versionCode = 922
        versionName = "0.9.22"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        ndk {
            abiFilters += "arm64-v8a"
        }

        externalNativeBuild {
            cmake {
                arguments += "-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON"
            }
        }
    }

    val releaseStorePath = System.getenv("SELFWARE_UPLOAD_STORE_FILE")?.takeIf { it.isNotBlank() }
        ?: System.getenv("SELFWARE_RELEASE_STORE_FILE")?.takeIf { it.isNotBlank() }
    val releaseStorePassword = System.getenv("SELFWARE_UPLOAD_STORE_PASSWORD")?.takeIf { it.isNotBlank() }
        ?: System.getenv("SELFWARE_RELEASE_STORE_PASSWORD")?.takeIf { it.isNotBlank() }
    val releaseKeyAlias = System.getenv("SELFWARE_UPLOAD_KEY_ALIAS")?.takeIf { it.isNotBlank() }
        ?: System.getenv("SELFWARE_RELEASE_KEY_ALIAS")?.takeIf { it.isNotBlank() }
    val releaseKeyPassword = System.getenv("SELFWARE_UPLOAD_KEY_PASSWORD")?.takeIf { it.isNotBlank() }
        ?: System.getenv("SELFWARE_RELEASE_KEY_PASSWORD")?.takeIf { it.isNotBlank() }
    val hasCompleteReleaseSigning = releaseStorePath != null &&
        file(releaseStorePath).isFile &&
        releaseStorePassword != null &&
        releaseKeyAlias != null &&
        releaseKeyPassword != null

    val requireReleaseSigningFlag = System.getenv("SELFWARE_REQUIRE_RELEASE_SIGNING")?.trim()
    val githubRef = System.getenv("GITHUB_REF")?.trim()
    val requireReleaseSigning = requireReleaseSigningFlag == "1" ||
        requireReleaseSigningFlag.equals("true", ignoreCase = true) ||
        githubRef?.startsWith("refs/tags/") == true ||
        project.findProperty("selfwareRequireReleaseSigning")?.toString()?.trim() == "1"
    val releaseTaskPrefixes = listOf("assembleRelease", "bundleRelease", "packageRelease", "publishRelease")
    val isReleaseBuildRequested = gradle.startParameter.taskNames.any { rawTask ->
        val taskLeaf = rawTask.substringAfterLast(':')
        releaseTaskPrefixes.any { prefix -> taskLeaf.startsWith(prefix, ignoreCase = true) }
    }
    if (isReleaseBuildRequested && requireReleaseSigning && !hasCompleteReleaseSigning) {
        throw GradleException(
            "Release signing keystore env vars (SELFWARE_UPLOAD_STORE_FILE / SELFWARE_RELEASE_STORE_FILE, " +
                "SELFWARE_UPLOAD_STORE_PASSWORD, SELFWARE_UPLOAD_KEY_ALIAS, SELFWARE_UPLOAD_KEY_PASSWORD) " +
                "pointing to an existing keystore file are required for release tag builds"
        )
    }

    signingConfigs {
        if (hasCompleteReleaseSigning) {
            create("release") {
                storeFile = file(requireNotNull(releaseStorePath))
                storePassword = releaseStorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            signingConfigs.findByName("release")?.let { signingConfig = it }
            ndk {
                debugSymbolLevel = "SYMBOL_TABLE"
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
        debug {
            isMinifyEnabled = false
            // Include x86_64 alongside arm64-v8a only when CI pre-stages jniLibs/x86_64/
            // so the exact SHA-256-bound staged debug APK executes natively under Linux KVM
            // while release builds remain strictly arm64-v8a-only.
            if (file("src/main/jniLibs/x86_64/libselfware_mobile_jni.so").exists()) {
                ndk {
                    abiFilters += "x86_64"
                }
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

    buildFeatures {
        compose = true
        buildConfig = true
    }

    sourceSets {
        getByName("main") {
            // Produced by `cargo ndk -t arm64-v8a -o app/src/main/jniLibs build --release -p selfware-mobile`
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }

    // CI pre-builds `libselfware_mobile_jni.so` with `aarch64-linux-android29-clang` and verifies
    // all 110 JNI symbols before invoking Gradle. Skip CMake when the prebuilt `.so` is already
    // staged in `jniLibs/arm64-v8a/` (or when `-PskipCmakeJni=true` is passed) so AGP never hits a
    // duplicate `lib/arm64-v8a/libselfware_mobile_jni.so` merge conflict, while local Android Studio
    // builds without the prebuilt `.so` still compile `selfware_jni.c` automatically via CMake.
    val prebuiltJniSo = file("src/main/jniLibs/arm64-v8a/libselfware_mobile_jni.so")
    val skipCmakeJni = project.findProperty("skipCmakeJni")?.toString()?.toBoolean() == true
    if (!skipCmakeJni && !prebuiltJniSo.exists()) {
        externalNativeBuild {
            cmake {
                path = file("src/main/cpp/CMakeLists.txt")
                version = "3.22.1"
            }
        }
    }

    androidResources {
        // Keep pre-bundled FunctionGemma GGUF / ONNX-GQA weights uncompressed in APK/AAB
        // for fast first-boot staging & zero-copy memory mapping (`openFd()`).
        noCompress += listOf("gguf", "onnx", "onnx_data")
    }

    packaging {
        jniLibs {
            // Android 15/16 16 KB page-size compliance: keep native .so libraries uncompressed
            // and 16 KB ZIP-aligned inside APK/AAB so bionic can mmap() them directly.
            useLegacyPackaging = false
        }
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2024.10.01")
    implementation(composeBom)
    androidTestImplementation(composeBom)

    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")

    // Pin NDK r27+ 16 KB-aligned graphics-path (overrides 1.0.1 LLD 14 build from Compose BOM 2024.10.01).
    implementation("androidx.graphics:graphics-path:1.1.0")

    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")

    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("androidx.security:security-crypto:1.1.0-alpha06")
    implementation("androidx.fragment:fragment-ktx:1.8.5")
    implementation("androidx.biometric:biometric:1.1.0")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")

    // Android 17 (API 37) removes InputManager.getInstance() reflection; Espresso 3.7.0+ switches
    // to Context.getSystemService(InputManager.class) on API 23+ (matching runner 1.7.0 / junit 1.3.0).
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.7.0")
    androidTestImplementation("androidx.test.uiautomator:uiautomator:2.3.0")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")

    constraints {
        androidTestImplementation("androidx.test.espresso:espresso-core:3.7.0") {
            because("Android 17 (API 37) removes InputManager.getInstance(); override older transitive Compose BOM pins")
        }
        androidTestImplementation("androidx.test:runner:1.7.0") {
            because("Aligned AndroidX Test 1.7.0 runner for Espresso 3.7.0 on Android 10-17")
        }
        androidTestImplementation("androidx.test.ext:junit:1.3.0") {
            because("Aligned AndroidX Test JUnit 1.3.0 for Espresso 3.7.0 on Android 10-17")
        }
    }

    debugImplementation("androidx.compose.ui:ui-tooling")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}

tasks.withType<Test>().configureEach {
    val hostJniDir = (project.findProperty("selfwareHostJniDir") as? String)
        ?.trim()
        ?.takeIf { it.isNotEmpty() }
        ?: System.getProperty("selfware.host.jni.dir")?.trim()?.takeIf { it.isNotEmpty() }
        ?: System.getenv("SELFWARE_HOST_JNI_DIR")?.trim()?.takeIf { it.isNotEmpty() }
    if (hostJniDir != null) {
        systemProperty("selfware.host.jni.dir", hostJniDir)
    }
}
