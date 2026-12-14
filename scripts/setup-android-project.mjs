#!/usr/bin/env node
/**
 * 初始化 / 重建 Tauri Android 工程。
 *
 * `pnpm tauri android init` 生成的是**骨架**，本工程还需要在骨架上叠加：
 *
 * 1. `tauri.android.conf.json`：移动端专属配置（identifier / 窗口尺寸 / CSP）；
 * 2. Gradle：`libbox.aar` 依赖、ABI 限定、minSdk、**applicationId 保持旧包名**；
 * 3. Kotlin 源码：`vpn/` 包（VPN service + Tauri 插件 + libbox 桥接）；
 * 4. AndroidManifest：VPN 权限与 `AppVpnService` 声明。
 *
 * 其中 3、4 的源码**在本仓库内**（`src-tauri/gen/android/app/src/main/`），
 * 只有 Gradle 配置会被 `init` 覆盖，因此这里把补丁固化成脚本，
 * 保证任何人重跑 init 后都能得到同样的工程。
 */

import { execFileSync } from 'node:child_process'
import {
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs'
import { dirname, join, resolve, join as joinPath } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url))
const REPO_ROOT = resolve(SCRIPT_DIR, '..')
const GRADLE_FILE = join(
  REPO_ROOT,
  'src-tauri',
  'gen',
  'android',
  'app',
  'build.gradle.kts',
)

const ANDROID_ROOT = join(REPO_ROOT, 'src-tauri', 'gen', 'android')
const APP_ROOT = join(ANDROID_ROOT, 'app')
const KOTLIN_SOURCE = join(REPO_ROOT, 'src-tauri', 'mobile', 'kotlin', 'cn', 'moncn', 'singbox')
const KOTLIN_TARGET = join(APP_ROOT, 'src', 'main', 'java', 'cn', 'moncn', 'singbox')
const MANIFEST_SOURCE = join(REPO_ROOT, 'src-tauri', 'mobile', 'AndroidManifest.xml')
const MANIFEST_TARGET = join(APP_ROOT, 'src', 'main', 'AndroidManifest.xml')
const ANDROID_RES_SOURCE = join(REPO_ROOT, 'src-tauri', 'mobile', 'android-res')
const ANDROID_RES_TARGET = join(APP_ROOT, 'src', 'main', 'res')

const log = (message) => console.log(`[android:setup] ${message}`)

/**
 * 把本仓库维护的 Kotlin 源码注入到 Tauri 生成的工程里。
 *
 * 源码**不放在 `gen/` 下**：`tauri android init` 会重建整个工程，
 * 放在那里会被无声覆盖。这里的源码是本仓库的事实来源，
 * `init` 之后重跑本脚本即可恢复。
 */
function syncKotlinSources() {
  if (!existsSync(KOTLIN_SOURCE)) {
    throw new Error(`Kotlin 源码目录不存在：${KOTLIN_SOURCE}`)
  }
  // 先清掉**我们注入的**旧文件再拷贝：
  // cpSync 不删除源目录里已移除的文件 → 旧 .kt 会留在 gen/ 里继续参与编译
  //（可能报重复类，或让已删除的实现悄悄复活）。
  //
  // 清理用**白名单**：只删 `vpn/` 目录与顶层的 `*.kt`。
  // Tauri 自己生成的文件在 `cn/moncn/singbox/generated/`（Rust.kt /
  // TauriActivity.kt 等），**在拷贝目标目录之内**，必须排除掉。
  mkdirSync(KOTLIN_TARGET, { recursive: true })
  rmSync(joinPath(KOTLIN_TARGET, 'vpn'), { recursive: true, force: true })
  for (const entry of readdirSync(KOTLIN_TARGET)) {
    if (entry === 'generated') continue
    if (entry.endsWith('.kt')) {
      rmSync(joinPath(KOTLIN_TARGET, entry), { force: true })
    }
  }
  cpSync(KOTLIN_SOURCE, KOTLIN_TARGET, { recursive: true, force: true })
  log('Kotlin 源码已注入（MainActivity + vpn/ 共 14 个文件）')
}

/** 把本仓库维护的 AndroidManifest 注入到 Tauri 生成的工程里。 */
function syncAndroidManifest() {
  if (!existsSync(MANIFEST_SOURCE)) {
    throw new Error(`AndroidManifest 源文件不存在：${MANIFEST_SOURCE}`)
  }
  mkdirSync(dirname(MANIFEST_TARGET), { recursive: true })
  writeFileSync(MANIFEST_TARGET, readFileSync(MANIFEST_SOURCE, 'utf8'), 'utf8')
  log('AndroidManifest 已注入（VPN 权限 + AppVpnService 声明）')
}

/**
 * 把本仓库维护的 Android 图标注入到 Tauri 生成的工程里。
 *
 * `tauri android init` 会放一套 **Tauri 默认图标**（黄蓝双环），
 * 与本项目的品牌图形完全无关 —— 用户装了之后桌面图标还是 Tauri 的。
 * 图标由 `python scripts/gen-android-icons.py` 从 `scripts/brand_spec.py`
 * 生成后固化到 `src-tauri/mobile/android-res/`：它是构建产物目录之外的
 * 事实来源，重跑 init 后由本脚本恢复（见 docs/brand-assets.md）。
 *
 * 同时删掉 Tauri 遗留的两份矢量默认图标：adaptive icon 走
 * `@mipmap/ic_launcher_foreground`，而残留的 `drawable-v24/..._foreground.xml`
 * 在部分 ROM 上会被优先解析，导致图标时好时坏。
 */
function syncAndroidResources() {
  if (!existsSync(ANDROID_RES_SOURCE)) {
    throw new Error(`Android 资源目录不存在：${ANDROID_RES_SOURCE}`)
  }

  const junk = [
    join(ANDROID_RES_TARGET, 'drawable', 'ic_launcher_background.xml'),
    join(ANDROID_RES_TARGET, 'drawable-v24', 'ic_launcher_foreground.xml'),
  ]
  for (const file of junk) {
    rmSync(file, { force: true })
  }

  for (const entry of readdirSync(ANDROID_RES_SOURCE)) {
    const source = join(ANDROID_RES_SOURCE, entry)
    const target = join(ANDROID_RES_TARGET, entry)
    if (!existsSync(target)) {
      cpSync(source, target, { recursive: true, force: true })
      continue
    }
    // 只覆盖同名文件，不清空目标目录（Tauri 自己生成的
    // values/colors.xml、字符串等资源还要留着）。
    for (const name of readdirSync(source)) {
      cpSync(join(source, name), join(target, name), { recursive: true, force: true })
    }
  }
  log('Android 图标已注入（S 徽标 + adaptive icon）')
}

/** 幂等地把一段文本插入到锚点之后（锚点不存在则抛错）。 */
function insertAfter(content, anchor, addition) {
  if (!content.includes(anchor)) {
    throw new Error(`Gradle 补丁锚点不存在：${anchor}`)
  }
  if (content.includes(addition.trim())) {
    return content
  }
  return content.replace(anchor, `${anchor}\n${addition}`)
}

/**
 * applicationId 必须保持旧安卓应用的包名 `cn.moncn.sing_box_windows`。
 *
 * 覆盖升级要求「同包名 + 同签名」，这样用户的订阅、配置与数据库能原地保留。
 * 而 Tauri 的 identifier 不允许下划线，所以源码包名（namespace）是
 * `cn.moncn.singbox`，两者不同是 Android 允许的。
 */
function patchApplicationId(content) {
  const legacy = 'cn.moncn.sing_box_windows'
  if (content.includes(`applicationId = "${legacy}"`)) {
    return content
  }
  return content.replace(
    /applicationId = "[^"]*"/,
    `applicationId = "${legacy}"`,
  )
}

function patchNamespace(content) {
  const target = 'cn.moncn.singbox'
  if (content.includes(`namespace = "${target}"`)) {
    return content
  }
  return content.replace(/namespace = "[^"]*"/, `namespace = "${target}"`)
}

function patchMinSdk(content) {
  if (content.includes('minSdk = 29')) {
    return content
  }
  return content.replace(/minSdk = \d+/, 'minSdk = 29')
}

function patchAbiFilters(content) {
  if (content.includes('abiFilters')) {
    return content
  }
  return insertAfter(
    content,
    '        targetSdk = 37',
    `        // libbox.aar 含 4 个 ABI（约 300 MB），不限定会让 APK 体积翻数倍。
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }`,
  )
}

function patchLibboxDependency(content) {
  if (content.includes('libs/libbox.aar')) {
    return content
  }
  return insertAfter(
    content,
    'dependencies {',
    `    // 进程内 sing-box 内核（gomobile 预编译产物，约 300 MB，不入库）。
    // 由 \`pnpm android:libbox\` 构建到 app/libs/。
    implementation(files("libs/libbox.aar"))`,
  )
}

/**
 * 发布签名配置。
 *
 * 从 `keystore.properties` 读取（该文件与 `.jks` 都不入库）：
 * 覆盖升级要求**同包名 + 同签名**，必须沿用旧安卓应用的 `release.jks`。
 * 缺少配置时：debug 构建照常可用；release 构建直接报错——
 * 静默产出一个未签名的 APK 只会让人在安装时才发现装不上。
 */
function patchSigningConfig(content) {
  if (content.includes('keystorePropertiesFile')) {
    return content
  }
  return insertAfter(
    content,
    '    buildTypes {',
    `    // 发布签名：密钥与口令都不入库，由维护者本地放置或 CI 注入。
    val keystorePropertiesFile = rootProject.file("keystore.properties")
    // 注意：这里不能用 Properties().apply { ... } —— apply 的 receiver 是 Properties，
    // 返回值却是 Unit，赋值后 keystoreProperties 会被推断成 Unit。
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
`,
  )
}

function patchReleaseSigningUsage(content) {
  if (content.includes('signingConfig = signingConfigs.getByName("release")')) {
    return content
  }
  return insertAfter(
    content,
    '        getByName("release") {',
    `            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }`,
  )
}

function patchCoroutines(content) {
  if (content.includes('kotlinx-coroutines-android')) {
    return content
  }
  return insertAfter(
    content,
    '    implementation("androidx.lifecycle:lifecycle-process:2.10.0")',
    `    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.10.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")`,
  )
}

function main() {
  if (!existsSync(GRADLE_FILE)) {
    log('未找到 Android 工程，先执行 `pnpm tauri android init`')
    execFileSync('pnpm', ['tauri', 'android', 'init', '--ci'], {
      cwd: REPO_ROOT,
      stdio: 'inherit',
      env: process.env,
    })
  }

  syncKotlinSources()
  syncAndroidManifest()
  syncAndroidResources()

  const original = readFileSync(GRADLE_FILE, 'utf8')
  const patched = [
    patchApplicationId,
    patchNamespace,
    patchMinSdk,
    patchAbiFilters,
    patchLibboxDependency,
    patchCoroutines,
    patchSigningConfig,
    patchReleaseSigningUsage,
  ].reduce((content, patch) => patch(content), original)

  if (patched !== original) {
    writeFileSync(GRADLE_FILE, patched, 'utf8')
    log('Gradle 配置已补丁：applicationId / namespace / minSdk / abiFilters / libbox 依赖')
  } else {
    log('Gradle 配置无需补丁')
  }
}

try {
  main()
} catch (error) {
  console.error(`[android:setup][ERROR] ${error.message}`)
  process.exit(1)
}
