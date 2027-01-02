# Sing-Box Windows 发布部署手册

这份文档只覆盖“如何把当前仓库发布出去”这件事，目标是下次直接照单执行，不再重复排查版本文件、tag 触发条件和发布入口。

## 发布模型

当前仓库采用“两阶段发布”：

1. 推送 `vX.Y.Z` tag
2. GitHub Actions 自动触发 `.github/workflows/release.yml`
3. CI 构建 Windows / Linux / macOS / Android 产物
4. 自动创建对应 tag 的 GitHub Pre-release
5. 验证通过后，手动触发 `.github/workflows/promote-release.yml`
6. 将同一 tag 转为正式版 Release

关键点：

- 触发条件是 `push.tags: v*`
- Release Notes 不是 GitHub 自动生成，而是从 `docs/CHANGELOG.md` 读取
- 预发布和正式发布共用同一个 tag
- 桌面端安装包同时内嵌 sing-box 与 Mihomo 双内核资源（`pnpm kernel:fetch` 拉取）；Android 端固定使用 libbox（sing-box 1.14.4）

## 发布前提

至少满足以下条件再开始发布：

- 本机已具备 Git 推送凭据
- 能推送到 `origin`
- 依赖已安装完成：`pnpm install`
- 当前分支代码已经合并到准备发布的状态

推荐的 Git 凭据方案二选一：

- HTTPS + Git Credential Manager
- SSH key + 可访问 GitHub

如果执行 `git push` 时出现凭据错误，例如：

```text
schannel: AcquireCredentialsHandle failed: SEC_E_NO_CREDENTIALS
```

先修复本机 GitHub 登录，再继续发布，不要跳过推送步骤。

## 安卓签名密钥（CI secrets）

`release.yml` 的 `build-android` job 需要四个仓库 secret，
缺少任何一个都会**直接失败**（不会静默产出未签名 APK）：

| Secret | 说明 |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | `release.jks` 的 Base64（`base64 -w0 release.jks`） |
| `ANDROID_KEYSTORE_PASSWORD` | keystore 口令 |
| `ANDROID_KEY_ALIAS` | 密钥别名 |
| `ANDROID_KEY_PASSWORD` | 密钥口令 |

⚠️ **必须沿用旧安卓应用的密钥**：覆盖升级要求「同包名 + 同签名」，
换钥会让已安装用户必须卸载重装（数据丢失）。

设置方式：

```bash
gh secret set ANDROID_KEYSTORE_BASE64 < <(base64 -w0 release.jks)
gh secret set ANDROID_KEYSTORE_PASSWORD
gh secret set ANDROID_KEY_ALIAS
gh secret set ANDROID_KEY_PASSWORD
```

APK 产物命名为 `sing-box-windows_<版本>_arm64.apk`，
随预发布一起上传；应用内的「检查更新」按 `.apk` + `arm64` 匹配。

## 版本号来源

发布前必须同步以下文件中的应用版本：

- `package.json`
- `src-tauri/Cargo.toml`
- `src-tauri/tauri.conf.json`
- `Cargo.lock`

其中 `Cargo.lock` 只需要同步根包 `sing-box-windows` 对应的版本。

## Changelog 规则

Release Notes 来自 `docs/CHANGELOG.md`，格式必须满足脚本要求：

```md
## [v2.2.7] - 2026-03-17
```

注意：

- tag 名必须和 changelog 标题版本一致
- 标题建议始终带 `v`
- 新版本发布前，把 `## [Unreleased]` 下准备发布的内容切成对应版本节

本地可先验证提取结果：

```bash
node .github/scripts/extract-release-notes.js v2.2.7
```

## 小版本发布步骤

以下示例以从 `2.2.6` 发布到 `2.2.7` 为例。

### 1. 确认工作区

```bash
git status --short --branch
git pull --ff-only
```

如果工作区有无关改动，先整理干净，再继续。

### 2. 修改版本号

同步更新：

- `package.json`
- `src-tauri/Cargo.toml`
- `src-tauri/tauri.conf.json`
- `Cargo.lock`

### 3. 更新 changelog

把：

```md
## [Unreleased]
```

下的已完成内容切到：

```md
## [v2.2.7] - 2026-03-17
```

### 4. 执行发布前校验

完整校验：

```bash
pnpm lint
pnpm type-check
pnpm test:kernel-targets
cd src-tauri && cargo clippy && cargo test
```

最少要补一条 release notes 提取校验：

```bash
node .github/scripts/extract-release-notes.js v2.2.7
```

### 5. 提交发布 commit

```bash
git add package.json src-tauri/Cargo.toml src-tauri/tauri.conf.json Cargo.lock docs/CHANGELOG.md
git commit -m "chore: release v2.2.7"
```

### 6. 创建 tag

```bash
git tag v2.2.7
```

如需附注 tag，可改为：

```bash
git tag -a v2.2.7 -m "v2.2.7"
```

### 7. 推送 commit 和 tag

```bash
git push origin master v2.2.7
```

如果默认分支未来改名，不要硬编码 `master`，改为当前默认分支名。

### 8. 验证预发布

推送成功后检查：

- GitHub Actions 中 `Release (Pre-release)` workflow 已触发
- Windows / Linux / macOS 三个平台构建全部成功
- GitHub Releases 中出现 `[Pre-release] v2.2.7`
- Release Notes 内容与 `docs/CHANGELOG.md` 对应版本节一致
- 附件包含预期产物

当前 workflow 期望的主要产物包括：

- Windows x64: `.msi`、`nsis .exe`、portable `.zip`
- Windows ARM64: `.msi`、`nsis .exe`、portable `-arm64.zip`
- Linux: `.deb`、`.rpm`、`.AppImage`
- macOS: `.dmg`、`.app.tar.gz`

## 安卓构建的硬约束

`build-android` job 里的 libbox 构建是整条流水线最脆弱的一环，四条约束缺一不可：

| 约束 | 原因 |
| --- | --- |
| **Go 固定 1.27.0**（`actions/setup-go`） | runner 预装的 1.26 上 gomobile 的 32 位 c-shared 链接会失败 |
| **NDK 固定 28.0.13004108** | 27.2 上 `armeabi-v7a` 编译失败；runner 预装的 30 上游不认 |
| **只构建 `android/arm64`**（`ANDROID_LIBBOX_PLATFORMS`） | 发布 APK 只打 aarch64，4 ABI 既慢一倍又踩 32 位坑 |
| **sing-box 版本固定 `v1.14.4`**（`--version`） | CI 里查 GitHub API 会被共享 IP 的匿名限额打成 403，产物也不可复现 |

另外三处脚本细节，改动时别退化：

- 上游 `cmd/internal/build_libbox` 在 main AAR 之后**无条件**再构建 `libbox-legacy.aar`。
  我们不发布 legacy，因此脚本在 legacy 失败但主 AAR 可解析时继续（退出码 74 即此场景）。
- `verify_16kb_alignment` 里 `readelf -l | awk` 的管道退出码非 0（awk 提前 exit 导致
  SIGPIPE），必须 `|| true` 且**不能**再赋值，否则会清掉已捕获的对齐值。
- 不能用 `trap ... RETURN` 清理临时目录：函数返回时 `local` 已出作用域，
  `set -u` 会报 `unbound variable` 并把成功当失败。

## 只发测试版（不转正式）

推送 `v*` tag 只会产生 **Pre-release**（`prerelease: true` + `make_latest: false`），
不会成为 Latest，也不会进正式版。适用于「发一个测试版本给用户试」：

```bash
git tag -a v2.6.0 -m "v2.6.0"
git push origin master v2.6.0
```

产物包含桌面各平台安装包与 `sing-box-windows_<版本>_arm64.apk`。

⚠️ **应用内的稳定通道看不到预发布**：检查更新默认读 `latest`，
而预发布不是 latest。要验证或使用测试版，需在「设置 → 维护 → 更新通道」
切到预览/测试通道，或在 Release 页面直接下载。

如果 CI 的安卓 job 失败需要重跑：

```bash
git tag -f -a v2.6.0 -m "v2.6.0"   # 修好代码后把 tag 移到新提交
git push --force origin v2.6.0
```

## 正式发布步骤

预发布验证通过后，手动触发 `.github/workflows/promote-release.yml`。

**只发测试版时不要执行这一节。**

输入：

- `tag`: `v2.2.7`
- `make_latest`: `true`

触发后会把同一 tag 的预发布转成正式版。

## 回滚与修正

如果 tag 刚创建但还未推送，可以直接本地删除重做：

```bash
git tag -d v2.2.7
```

如果 tag 已推送但版本内容有误，处理要谨慎：

- 优先新发一个修正版本，例如 `v2.2.8`
- 不要默认删除并重写已公开的发布 tag

如果确认当前 tag 仍处于预发布验证阶段，且必须用同一个版本号重发（例如修复刚发布预览包中的阻断问题），按以下顺序撤回并重新触发：

```bash
# 1. 先确保修复 commit 已经推到默认分支
git push origin master

# 2. 删除 GitHub 预发布和远端 tag
gh release delete v2.2.7 --yes --cleanup-tag

# 3. 将本地 tag 移到新的修复 commit
git tag -f v2.2.7 HEAD

# 4. 重新推送 tag，触发 release.yml 再构建预发布
git push origin v2.2.7
```

注意：

- 只在预发布未转正式版、用户还未广泛下载时使用这条路径
- 已正式发布或已经公开分发的版本，优先递增补丁版本重新发布
- `gh release delete --cleanup-tag` 会删除远端 tag；执行前确认 tag 名无误

## 故障排查

### `git push` 凭据失败

表现：

```text
schannel: AcquireCredentialsHandle failed: SEC_E_NO_CREDENTIALS
```

处理：

- 检查 Git Credential Manager 是否可用
- 重新登录 GitHub
- 或改用已配置好的 SSH key

### `release.yml` 未触发

检查：

- 推送的是不是 `v*` tag
- tag 是否真的已推到远端
- `.github/workflows/release.yml` 是否仍然监听 `push.tags`

### Release Notes 为空或报错

检查：

- `docs/CHANGELOG.md` 是否存在该版本标题
- 标题格式是否为 `## [vX.Y.Z] - YYYY-MM-DD`
- tag 与 changelog 标题版本是否完全一致

### Linux 产物缺失

检查：

- workflow 是否仍安装 RPM / AppImage 所需系统依赖
- 是否仍通过 `scripts/tauri-wrapper.mjs` 进入构建
- `tauri.conf.json` 的 `bundle.targets` 是否包含 `deb`、`rpm`、`appimage`

### macOS 任务被瞬间取消（无 runner、0 个 step）

表现：预发布里 macOS 那一腿的状态是 `cancelled`，且 `startedAt` 与 `completedAt`
只差 1 秒，job 的 `runner_name` 为空 —— **任务从未拿到 runner**，不是构建失败。

最常见原因是 **runner 镜像已退役**：`runs-on` 用了 GitHub 已下架的标签时，
分配不到 runner，任务会被立刻取消（不是排队等待）。

已知退役：

| 标签                | 退役日期       | 替代                                        |
| ------------------- | -------------- | ------------------------------------------- |
| `macos-14`          | 2026-11-02     | `macos-15`（同为 arm64 固定版本）           |
| `macos-14-large`    | 2026-11-02     | `macos-15-large` / `macos-15-intel`（x64）  |
| `macos-14-xlarge`   | 2026-11-02     | `macos-15-xlarge`                           |

处理：

1. 把 `runs-on` 改成仍受支持的标签 —— 保持「钉版」意图就用同系列的
   `macos-15`（arm64）/ `macos-15-intel`（x64），**不要**换成 `macos-latest`
   （会丢掉「避开 latest 镜像回归」的初衷）；
2. 改完重新触发：删掉远端 tag → tag 移到修复 commit → 重推 tag；
3. 顺带核对 `docs/release-playbook.md` 与根 `AGENTS.md` 的 runner 描述是否也要同步。

排查 runner 镜像是否可用：

```bash
# 看 job 是否拿到 runner（空 = 没拿到，是平台侧问题而非构建失败）
gh api repos/<owner>/<repo>/actions/runs/<run_id>/jobs \
  --jq '.jobs[] | "\(.name) runner=\(.runner_name) \(.started_at) → \(.completed_at)"'
```

### 预发布任务被取消（平台侧临时故障）

与上面的「镜像退役」不同：若是 `runner` 已分配、跑了几分钟才被取消，
多半是 GitHub 平台侧的临时故障。确认
[GitHub 状态页](https://www.githubstatus.com/) 已恢复后重跑即可：

```bash
gh run rerun <run_id> --failed
```

## 快速命令模板

把版本变量改掉后可直接执行：

```bash
# 例：发布 2.2.7
git status --short --branch
node .github/scripts/extract-release-notes.js v2.2.7
git add package.json src-tauri/Cargo.toml src-tauri/tauri.conf.json Cargo.lock docs/CHANGELOG.md
git commit -m "chore: release v2.2.7"
git tag v2.2.7
git push origin master v2.2.7
```

## 本次状态记录

2026-03-17 本地已完成：

- 版本同步到 `2.2.7`
- changelog 切出 `v2.2.7`
- 创建 commit `6629e14`
- 创建 tag `v2.2.7`

当时未完成的唯一阻塞项是远端凭据不可用，导致 `git push origin master v2.2.7` 失败。
