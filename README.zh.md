<div align="center">
  <img src="src/assets/icon.png" alt="Sing-Box GUI Client" width="120" height="120">

  <h1>Sing-Box Windows</h1>

  <p>
    <strong>基于 Tauri 2 + Vue 3 的多内核（sing-box / Mihomo）跨平台图形客户端，支持 Windows、Linux、macOS 与 Android</strong>
  </p>

  <p>
    <a href="#功能特性">✨ 功能特性</a> •
    <a href="#架构概览">🏗️ 架构概览</a> •
    <a href="#快速开始">🚀 快速开始</a> •
    <a href="#开发">🛠️ 开发</a> •
    <a href="#文档">📚 文档</a>
  </p>

  <p>
    <a href="README.zh.md">🇨🇳 中文</a> •
    <a href="README.md">🇺🇸 English</a>
  </p>

  <p>
    <a href="https://github.com/xinggaoya/sing-box-windows/releases">
      <img src="https://img.shields.io/github/v/release/xinggaoya/sing-box-windows?style=for-the-badge&logo=github" alt="GitHub release">
    </a>
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20Android-blue?style=for-the-badge&logo=tauri" alt="Platform">
    <img src="https://img.shields.io/badge/stack-Tauri%202%20%2B%20Vue%203-purple?style=for-the-badge" alt="Stack">
    <img src="https://img.shields.io/badge/license-MIT-green?style=for-the-badge" alt="License">
  </p>
</div>

---

## 项目介绍

Sing-Box Windows 是一个多内核（桌面端支持 sing-box / Mihomo，移动端固定 sing-box）的现代跨平台客户端，目标是把订阅导入、代理模式切换、运行状态查看和桌面/移动端集成整合成一套更顺手的跨平台体验。

> 桌面端采用多内核架构：`kernel-contract` 统一内核标识与能力矩阵，sing-box 走配置生成 + 官方 gRPC，Mihomo 直接运行原生 Clash YAML 并通过 Clash REST/WS 交互；订阅可识别格式并自动选择首选内核，切换失败自动回滚。Android 端已作为 Tauri 移动目标并入本仓库，使用进程内 libbox 实现 VPN 模式，与桌面端共用 Vue 前端、共享核心与构建流水线。

## 功能特性

- **订阅导入**：支持 sing-box JSON、Clash/Mihomo YAML、URI 列表三类输入（含 `tuic://`、`anytls://`）。
- **多内核架构（桌面端）**：通过 `kernel-contract` 统一内核标识、能力矩阵与安装态；sing-box 使用配置生成 + 官方 gRPC API，Mihomo 直接运行原生 Clash YAML + Clash REST/WS。两个内核独立安装、配置与切换，同一时刻只运行一个活跃内核；订阅按格式自动选择首选内核，切换失败自动回滚。
- **代理模式**：桌面端支持系统代理、TUN 模式、手动模式；Android 通过 VPN（TUN）接管流量。
- **移动端（Android）**：进程内 libbox（sing-box）VPN、底部 Tab 导航、订阅/节点/连接/日志、APK 应用内更新；与桌面端共用共享核心。
- **运行态可视化**：实时查看流量、活跃连接、规则、日志与内存，支持整组测速（Mihomo 另支持单节点测速）与网络质量测试。
- **内核管理**：桌面端支持内嵌双内核、版本下载、手动导入与启动自愈；移动端使用内嵌 libbox。
- **桌面集成**：支持托盘、开机启动、开机隐藏到托盘、轻量模式（关闭时销毁主窗口）、更新检查、窗口状态记忆。
- **可靠性能力**：提供备份恢复、订阅回滚、更新通道、内核自愈重启，以及结构化启动诊断与可操作的失败排查提示。
- **设置导航**：设置页按使用场景分组为 Tab 导航（基础偏好、内核管理、网络与高级配置、维护备份、关于信息）。
- **多语言**：内置 `zh-CN`、`en-US`、`ja-JP`、`ru-RU`。

## 架构概览

- **前端**：Vue 3 + TypeScript + Pinia + Vue Router + Vue I18n + Naive UI。
- **桥接层**：通过 Tauri `invoke` 执行命令，通过 Tauri event 推送运行时事件。
- **后端**：Rust + Tauri 2，按 `shared`（两端共用）、`desktop`（桌面专属）、`mobile`（移动端）、`constants` 分层。
- **多内核**：`crates/kernel-contract` 定义内核契约与能力矩阵，`crates/singbox-core` 生成 sing-box 配置，`crates/mihomo-core` 叠加/编译 Mihomo 原生 YAML；`shared/proxy_service` 按活跃内核分派到 gRPC 或 Clash REST。
- **移动端（Android）**：Tauri 移动目标 + Kotlin 插件（`VpnService` / `libbox.aar`），Rust 与 Kotlin 通过 Tauri 插件桥接；与桌面端共用 `crates/singbox-core`、`crates/singbox-api`。
- **存储**：基于 SQLite 的本地持久化，保存应用设置、订阅、语言、主题、更新偏好等数据。
- **构建链路**：`scripts/tauri-wrapper.mjs` 会在 `tauri dev/build` 前注入目标平台对应的内核资源；Android 工程初始化与 libbox 构建由 `scripts/setup-android-project.mjs`、`scripts/build-android-libbox.sh` 负责。

## 支持的订阅格式

| 格式 | 输入方式 | 说明 |
| --- | --- | --- |
| sing-box JSON | 原始 JSON 配置 | 解析顶层 `outbounds` |
| Clash / Mihomo YAML | YAML 订阅 | 桌面端原生 YAML 直接运行；移动端固定 sing-box，使用生成的兼容配置 |
| URI 列表 | `vmess://`、`vless://`、`trojan://`、`ss://`、`hysteria2://`、`tuic://`、`anytls://` | 支持单条或多条节点 |

当前 sing-box 配置生成路径支持的节点类型包括 `vless`、`vmess`、`trojan`、`shadowsocks`、`shadowsocksr`、`socks`、`http`、`hysteria2`、`tuic`、`anytls`；Mihomo 原生订阅直接保留订阅自带节点与协议，兼容回退编译支持 VMess / VLESS / Trojan / Shadowsocks / Hysteria / Hysteria2 / TUIC / AnyTLS / SOCKS / HTTP / WireGuard / Snell。

## 快速开始

1. 从 [GitHub Releases](https://github.com/xinggaoya/sing-box-windows/releases) 下载桌面端安装包或 Android APK。
2. 在 **订阅** 页面导入订阅内容。
3. 在 **代理** 页面选择节点；桌面端在 **设置 → 内核** 选择 sing-box 或 Mihomo。
4. 在 **首页** 启动内核（Android 为连接 VPN），并在相关页面检查流量或连接状态。

## 界面截图

<div align="center">
  <img src="docs/image.png" alt="Sing-Box GUI Client Interface" width="880">
  <p><em>主界面包含代理控制、运行状态与多页面导航</em></p>
</div>

## 开发

```bash
# 安装依赖
pnpm install

# 首次环境建议执行；dev/build 在缺失时也会自动拉取
pnpm kernel:fetch

# 启动桌面开发环境
pnpm tauri dev

# 前端检查
pnpm type-check
pnpm lint

# 后端检查
cd src-tauri && cargo clippy && cargo test

# 构建发布产物
pnpm tauri build

# Android（Tauri 移动目标；前置环境与签名见 docs/development.md、docs/release-playbook.md）
pnpm android:setup     # 初始化 / 重建 Android 工程（可重复执行）
pnpm android:libbox    # 构建 libbox.aar（Linux/macOS 宿主）
pnpm android:dev       # 连接真机调试
pnpm android:build     # 构建 APK / AAB
```

## 本地数据目录

所有数据默认都保存在本机，不上传云端。

- **Windows**：`%LOCALAPPDATA%\sing-box-windows\`
- **Linux**：`~/.local/share/sing-box-windows/`
- **macOS**：`~/Library/Application Support/sing-box-windows/`
- **Android**：应用私有目录 `/data/user/0/cn.moncn.sing_box_windows/`（由系统管理，随应用卸载清理）

目录中通常包含 SQLite 数据库、生成后的配置文件、日志、备份文件以及已下载的内核元数据。

## 文档

- [English README](README.md)
- [开发文档](docs/development.md)
- [多内核架构](docs/multi-kernel-architecture.md)
- [移动端平台扩展](docs/mobile-platform-extension.md)
- [发布部署手册](docs/release-playbook.md)
- [多语言文档](docs/i18n.md)
- [更新日志](docs/CHANGELOG.md)

## 贡献

欢迎提交 Issue 和 Pull Request。

1. 在 [Issues](https://github.com/xinggaoya/sing-box-windows/issues) 报告问题
2. 在 [Discussions](https://github.com/xinggaoya/sing-box-windows/discussions) 讨论需求
3. 提交改动时尽量保持与现有架构和质量门禁一致

## 致谢

- [Sing-Box](https://github.com/SagerNet/sing-box)
- [Mihomo](https://github.com/MetaCubeX/mihomo)
- [Tauri](https://tauri.app/)
- [Vue.js](https://vuejs.org/)
- [Naive UI](https://www.naiveui.com/)
- [Vite](https://vitejs.dev/)

---

<div align="center">
  <p><strong>由 XingGao 用 ❤️ 构建</strong></p>
  <p>
    <strong>声明：</strong>本项目仅用于学习与交流，请遵守当地法律法规并合理使用。
  </p>
</div>
