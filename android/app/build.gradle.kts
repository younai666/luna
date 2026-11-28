import java.util.Properties

plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

val signingEnvironment = mapOf(
    "storeFile" to providers.environmentVariable("LUNA_KEYSTORE_FILE").orNull,
    "storePassword" to providers.environmentVariable("LUNA_KEYSTORE_PASSWORD").orNull,
    "keyAlias" to providers.environmentVariable("LUNA_KEY_ALIAS").orNull,
    "keyPassword" to providers.environmentVariable("LUNA_KEY_PASSWORD").orNull,
)
val signingProperties = rootProject.file("key.properties")
val signingValues = when {
    signingEnvironment.values.any { it != null } -> signingEnvironment
    signingProperties.isFile -> Properties().apply {
        signingProperties.inputStream().use { load(it) }
    }.let { properties -> signingEnvironment.keys.associateWith(properties::getProperty) }
    else -> null
}
require(signingValues == null || signingValues.values.none { it.isNullOrBlank() }) {
    "Set all four Luna release signing values in the environment or android/key.properties."
}
val localTestSigning = providers.environmentVariable("LUNA_LOCAL_TEST_SIGNING").orNull == "true"
val publicBeta = providers.environmentVariable("LUNA_PUBLIC_BETA").orNull == "true"
require(!publicBeta || (signingValues != null && !localTestSigning)) {
    "A public Luna Beta must use an explicit release key, not local test signing."
}
val compactApk = providers.environmentVariable("LUNA_COMPACT_APK")
    .orElse(providers.gradleProperty("lunaCompactApk"))
    .map { it == "true" }
    .orElse(false)

android {
    namespace = "com.luna.luna"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "com.luna.luna"
        manifestPlaceholders["lunaAppLabel"] = "Luna"
        // You can update the following values to match your application needs.
        // For more information, see: https://flutter.dev/to/review-gradle-config.
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    val releaseSigning = signingValues?.let { values ->
        signingConfigs.create("lunaRelease") {
            storeFile = rootProject.file(values.getValue("storeFile")!!)
            storePassword = values.getValue("storePassword")
            keyAlias = values.getValue("keyAlias")
            keyPassword = values.getValue("keyPassword")
        }
    }

    buildTypes {
        release {
            signingConfig = releaseSigning ?: if (localTestSigning) {
                signingConfigs.getByName("debug")
            } else {
                null
            }
            if (publicBeta) {
                applicationIdSuffix = ".beta"
                manifestPlaceholders["lunaAppLabel"] = "Luna Beta"
            } else if (localTestSigning && providers.environmentVariable("LUNA_ISOLATED_TEST").orNull == "true") {
                applicationIdSuffix = ".validation"
            }
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }

    packaging {
        jniLibs {
            // Compact direct-download APKs extract libraries during install.
            // The default keeps page-aligned libraries for in-place loading.
            useLegacyPackaging = compactApk.get()
        }
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
