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

android {
    compileSdk = 37
    // namespace 决定源码包名（R 类 / BuildConfig），跟随 Tauri identifier；
    // applicationId 才是安装包名 —— 两者不同是 Android 允许的。
    namespace = "cn.moncn.singbox"
    defaultConfig {
        manifestPlaceholders["usesCleartextTraffic"] = "false"
        applicationId = "cn.moncn.sing_box_windows"
        // 与旧安卓应用保持一致（minSdk 29），确保能覆盖升级既有安装
        minSdk = 29
        targetSdk = 37
        // 只保留发布目标架构：libbox.aar 含 4 个 ABI（约 300 MB），
        // 不限定会让 APK 体积翻数倍。
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
    }
    // 发布签名：从 keystore.properties 读取（该文件与 .jks 都不入库）。
    // 覆盖升级要求**同包名 + 同签名**，因此必须沿用旧安卓应用的 release.jks。
    //
    // 缺少配置时：debug 构建照常可用；release 构建**直接报错**——
    // 静默产出一个未签名的 APK 只会让人在安装时才发现装不上。
    val keystorePropertiesFile = rootProject.file("keystore.properties")
    // 注意：这里不能用 `Properties().apply { ... }` —— apply 的 receiver 是 Properties，
    // 返回值却是 Unit，赋值后 `keystoreProperties` 会被推断成 Unit。
    val keystoreProperties = Properties()
    if (keystorePropertiesFile.exists()) {
        keystorePropertiesFile.inputStream().use { keystoreProperties.load(it) }
    }
    val hasReleaseSigning = keystoreProperties.containsKey("storeFile")

    // release 任务且没有签名配置 → 立即失败，给出可操作的提示。
    val isReleaseBuild = gradle.startParameter.taskNames.any {
        it.contains("Release", ignoreCase = true)
    }
    if (isReleaseBuild && !hasReleaseSigning) {
        throw GradleException(
            "发布构建缺少签名配置：请在 gen/android/ 下放置 keystore.properties，" +
                "内容需含 storeFile / storePassword / keyAlias / keyPassword，" +
                "且 storeFile 指向的 .jks 存在。覆盖升级要求与旧安卓应用同签名。"
        )
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                // storeFile 相对 **rootProject**（gen/android/）解析，
                // 不是相对 app 模块 —— 否则会拼成 app/app/signing/...。
                storeFile = rootProject.file(keystoreProperties.getProperty("storeFile"))
                storePassword = keystoreProperties.getProperty("storePassword")
                keyAlias = keystoreProperties.getProperty("keyAlias")
                keyPassword = keystoreProperties.getProperty("keyPassword")
                enableV1Signing = true
                enableV2Signing = true
            }
        }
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
            if (hasReleaseSigning) {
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
    // 进程内 sing-box 内核（gomobile 预编译产物，约 300 MB，不入库）。
    // 由 `pnpm android:libbox` 构建到 app/libs/。
    implementation(files("libs/libbox.aar"))
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.10.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

apply(from = file("tauri.build.gradle.kts"))
