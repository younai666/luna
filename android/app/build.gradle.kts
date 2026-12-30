import java.security.KeyStore
import java.security.MessageDigest
import java.util.Properties

plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

val localTestSigning = providers.environmentVariable("LUNA_LOCAL_TEST_SIGNING").orNull == "true"
val publicBeta = providers.environmentVariable("LUNA_PUBLIC_BETA").orNull == "true"
val signingEnvironment = mapOf(
    "storeFile" to providers.environmentVariable("LUNA_KEYSTORE_FILE").orNull,
    "storePassword" to providers.environmentVariable("LUNA_KEYSTORE_PASSWORD").orNull,
    "keyAlias" to providers.environmentVariable("LUNA_KEY_ALIAS").orNull,
    "keyPassword" to providers.environmentVariable("LUNA_KEY_PASSWORD").orNull,
)
val signingProperties = rootProject.file("key.properties")
val signingValues = when {
    localTestSigning -> null
    signingEnvironment.values.any { it != null } -> signingEnvironment
    signingProperties.isFile -> Properties().apply {
        signingProperties.inputStream().use { load(it) }
    }.let { properties -> signingEnvironment.keys.associateWith(properties::getProperty) }
    else -> null
}
require(signingValues == null || signingValues.values.none { it.isNullOrBlank() }) {
    "Set all four Luna release signing values in the environment or android/key.properties."
}
require(!publicBeta || signingValues != null) {
    "Set the Luna release signing values and disable local test signing for GitHub builds."
}
val releasePolicy = Properties().apply {
    rootProject.file("github-release.properties").inputStream().use { load(it) }
}
if (publicBeta) {
    // Direct-download APKs use the same versionCode across ABIs. The floor
    // exceeds the highest code ever published with Flutter's legacy offsets.
    extensions.extraProperties["force-version-code-ignoring-abi"] = true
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
        val buildCode = flutter.versionCode
        val minimumGithubCode = releasePolicy.getProperty("minimumVersionCode").toInt()
        require(!publicBeta || buildCode >= minimumGithubCode) {
            "GitHub APKs require versionCode $minimumGithubCode or higher. Update pubspec.yaml before release."
        }
        versionCode = buildCode
        versionName = flutter.versionName
    }

    val releaseSigning = signingValues?.let { values ->
        val keystoreFile = rootProject.file(values.getValue("storeFile")!!)
        val alias = values.getValue("keyAlias")!!
        if (publicBeta) {
            val password = values.getValue("storePassword")!!.toCharArray()
            val certificate = try {
                val keystore = KeyStore.getInstance(keystoreFile, password)
                require(keystore.isKeyEntry(alias)) { "The Luna signing alias must contain a private key." }
                requireNotNull(keystore.getCertificate(alias)) { "The Luna signing certificate is missing." }
            } finally {
                password.fill('\u0000')
            }
            val fingerprint = MessageDigest.getInstance("SHA-256").digest(certificate.encoded)
                .joinToString("") { "%02x".format(it.toInt() and 0xff) }
            require(fingerprint == releasePolicy.getProperty("certificateSha256")) {
                "The release certificate must match the signing certificate of the published Luna Beta."
            }
        }
        signingConfigs.create("lunaRelease") {
            storeFile = keystoreFile
            storePassword = values.getValue("storePassword")
            keyAlias = alias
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
                applicationIdSuffix = releasePolicy.getProperty("applicationId").removePrefix("com.luna.luna")
                manifestPlaceholders["lunaAppLabel"] = "Luna"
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
            excludes += setOf(
                "/META-INF/{AL2.0,LGPL2.1}",
                "/META-INF/androidx/**/LICENSE.txt",
                "/META-INF/*.version",
                "/META-INF/kotlinx_*.version",
                "/META-INF/version-control-info.textproto",
                "/META-INF/*.kotlin_module",
                "/kotlin/**",
                "/DebugProbesKt.bin",
            )
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.18.0")
    implementation("androidx.work:work-runtime:2.12.0")
    testImplementation("junit:junit:4.13.2")
}

flutter {
    source = "../.."
}
