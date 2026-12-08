import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

fun resolveCargoVersion(): String? {
    val cargoToml = rootProject.file("../../Cargo.toml")
    if (!cargoToml.exists()) return null
    val match = Regex("""(?m)^\s*version\s*=\s*"(\d+\.\d+\.\d+)"""").find(cargoToml.readText())
    return match?.groupValues?.get(1)
}

fun semverToVersionCode(version: String): Int {
    val parts = version.split(".")
    if (parts.size != 3) return 1
    val major = parts[0].toIntOrNull() ?: return 1
    val minor = parts[1].toIntOrNull() ?: return 1
    val patch = parts[2].toIntOrNull() ?: return 1
    return major * 1_000_000 + minor * 1_000 + patch
}

val resolvedVersionName: String =
    tauriProperties.getProperty("tauri.android.versionName")
        ?: resolveCargoVersion()
        ?: "1.0"
val resolvedVersionCode: Int =
    tauriProperties.getProperty("tauri.android.versionCode")?.toIntOrNull()
        ?: semverToVersionCode(resolvedVersionName)

fun resolveEnvOrLocal(key: String, trimValue: Boolean = true): String? {
    val rawEnv = System.getenv(key)
    val envVal = if (trimValue) rawEnv?.trim() else rawEnv
    if (!envVal.isNullOrEmpty()) return envVal

    val envLocalFile = rootProject.file("../../../.env.local")
    if (envLocalFile.exists()) {
        for (rawLine in envLocalFile.readLines()) {
            val line = rawLine.trim()
            if (line.isNotEmpty() && !line.startsWith("#")) {
                val eqIdx = line.indexOf('=')
                if (eqIdx > 0 && line.substring(0, eqIdx).trim() == key) {
                    val rawVal = line.substring(eqIdx + 1).trim()
                    val unquoted =
                        if (rawVal.length >= 2 && ((rawVal.startsWith('"') && rawVal.endsWith('"')) || (rawVal.startsWith('\'') && rawVal.endsWith('\'')))) {
                            rawVal.substring(1, rawVal.length - 1)
                        } else {
                            rawVal
                        }
                    val value = if (trimValue) unquoted.trim() else unquoted
                    if (value.isNotEmpty()) return value
                }
            }
        }
    }
    return null
}

val googleOAuthRedirectScheme: String = run {
    val cid = resolveEnvOrLocal("GOOGLE_ANDROID_CLIENT_ID") ?: ""
    val suffix = ".apps.googleusercontent.com"
    if (cid.endsWith(suffix) && cid.length > suffix.length) {
        "com.googleusercontent.apps." + cid.removeSuffix(suffix)
    } else {
        "hu.nrt.epgviewer.oauth"
    }
}

val releaseKeystorePath: String? = resolveEnvOrLocal("ANDROID_KEYSTORE_PATH")
val releaseKeystorePassword: String? = resolveEnvOrLocal("ANDROID_KEYSTORE_PASSWORD", trimValue = false)
val releaseKeyAlias: String? = resolveEnvOrLocal("ANDROID_KEY_ALIAS")
val releaseKeyPassword: String? = resolveEnvOrLocal("ANDROID_KEY_PASSWORD", trimValue = false)
val hasReleaseSigningConfig: Boolean =
    releaseKeystorePath != null &&
        file(releaseKeystorePath).exists() &&
        releaseKeystorePassword != null &&
        releaseKeyAlias != null &&
        releaseKeyPassword != null

android {
    compileSdk = 37
    namespace = "hu.nrt.epgviewer"
    signingConfigs {
        if (hasReleaseSigningConfig) {
            create("release") {
                storeFile = file(releaseKeystorePath!!)
                storePassword = releaseKeystorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }
    defaultConfig {
        manifestPlaceholders["usesCleartextTraffic"] = "false"
        manifestPlaceholders["googleOAuthRedirectScheme"] = googleOAuthRedirectScheme
        applicationId = "hu.nrt.epgviewer"
        minSdk = 26
        targetSdk = 37
        versionCode = resolvedVersionCode
        versionName = resolvedVersionName
    }
    buildTypes {
        getByName("debug") {
            manifestPlaceholders["usesCleartextTraffic"] = "true"
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {
                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            if (hasReleaseSigningConfig) {
                signingConfig = signingConfigs.getByName("release")
            }
            optimization {
               enable = true
            }
            proguardFiles(
                *fileTree(".") {
                  include("**/*.pro")
                  exclude("build/**")
                }.files.toTypedArray()
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    buildFeatures {
        buildConfig = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

apply(from = file("tauri.build.gradle.kts"))

abstract class CopyReleaseApkTask : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val sourceApk: RegularFileProperty

    @get:OutputFile
    abstract val destinationApk: RegularFileProperty

    @TaskAction
    fun copyApk() {
        val src = sourceApk.get().asFile
        val dst = destinationApk.get().asFile
        dst.parentFile?.mkdirs()
        src.copyTo(dst, overwrite = true)
    }
}

val releaseApkVersionName = resolvedVersionName
val releaseApkVariants = listOf(
    "arm64" to "Arm64",
    "universal" to "Universal",
)

releaseApkVariants.forEach { (abi, variantPrefix) ->
    val assembleTaskName = "assemble${variantPrefix}Release"
    val packageTaskName = "package${variantPrefix}Release"
    val copyTask = tasks.register<CopyReleaseApkTask>("copyReleaseApk_${abi}") {
        val apkDir = layout.buildDirectory.dir("outputs/apk/$abi/release")
        sourceApk.set(apkDir.map { it.file("app-$abi-release.apk") })
        destinationApk.set(apkDir.map { it.file("epg-viewer-$releaseApkVersionName-$abi-release.apk") })
        mustRunAfter(assembleTaskName, packageTaskName)
    }
    tasks.matching { it.name == assembleTaskName }.configureEach {
        finalizedBy(copyTask)
    }
}
