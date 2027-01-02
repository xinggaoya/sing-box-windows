<div align="center">
  <img src="src/assets/icon.png" alt="Sing-Box GUI Client" width="120" height="120">

  <h1>Sing-Box Windows</h1>

  <p>
    <strong>A multi-kernel (sing-box / Mihomo) cross-platform GUI client for Windows, Linux, macOS, and Android built with Tauri 2 + Vue 3</strong>
  </p>

  <p>
    <a href="#features">✨ Features</a> •
    <a href="#architecture">🏗️ Architecture</a> •
    <a href="#quick-start">🚀 Quick Start</a> •
    <a href="#development">🛠️ Development</a> •
    <a href="#documentation">📚 Documentation</a>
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

## Overview

Sing-Box Windows is a modern multi-kernel cross-platform client (desktop supports sing-box / Mihomo; mobile stays on sing-box). It provides a cleaner workflow for importing subscriptions, switching proxy modes, inspecting runtime state, and managing desktop/mobile integration across Windows, Linux, macOS, and Android.

> Desktop uses a multi-kernel architecture: `kernel-contract` unifies kernel identity and capability matrices; sing-box uses generated config plus the official gRPC API, while Mihomo runs native Clash YAML through the Clash REST/WS API. Subscriptions detect their native format and auto-select the preferred kernel, with rollback on failure. Android is maintained in this repository as a Tauri mobile target, running an in-process libbox VPN and sharing the Vue frontend, core crates, and build pipeline with desktop.

## Features

- **Subscription import**: Supports sing-box JSON, Clash/Mihomo YAML, and URI list input (including `tuic://` and `anytls://`).
- **Multi-kernel architecture (desktop)**: `kernel-contract` unifies kernel identity, capabilities, and installation state; sing-box uses generated config plus the official gRPC API, while Mihomo runs native Clash YAML with Clash REST/WS. The two kernels install, configure, and switch independently, with only one active kernel at a time; subscriptions auto-select the preferred kernel by format and roll back on failure.
- **Proxy modes**: Desktop supports system proxy, TUN, and manual modes; Android routes traffic through a VPN (TUN).
- **Mobile (Android)**: In-process libbox (sing-box) VPN, bottom-tab navigation, subscriptions/nodes/connections/logs, and in-app APK updates; shares the core crates with desktop.
- **Runtime visibility**: Monitor traffic, active connections, rules, logs, and memory in real time, with group latency tests (plus per-node tests on Mihomo) and network quality tests.
- **Kernel management**: Desktop supports built-in dual kernels, version download, manual import, and startup self-healing; mobile uses the embedded libbox.
- **Desktop integration**: Tray mode, auto-start, hide-to-tray on autostart, lightweight mode (destroy the main window on close), update checks, and window state persistence.
- **Reliability tools**: Backup/restore, subscription rollback, update channels, self-heal restart logic, and structured startup diagnostics with actionable failure hints.
- **Settings navigation**: Tabbed settings grouped by use case (basic preferences, kernel, network/advanced, maintenance, about).
- **Localization**: Built-in `zh-CN`, `en-US`, `ja-JP`, and `ru-RU`.

## Architecture

- **Frontend**: Vue 3 + TypeScript + Pinia + Vue Router + Vue I18n + Naive UI.
- **Bridge layer**: Tauri `invoke` commands for request/response, Tauri events for runtime updates.
- **Backend**: Rust + Tauri 2, with modules split into `shared` (shared by desktop and mobile), `desktop`, `mobile`, and `constants`.
- **Multi-kernel**: `crates/kernel-contract` defines the kernel contract and capabilities, `crates/singbox-core` generates sing-box configs, and `crates/mihomo-core` overlays/compiles native Mihomo YAML; `shared/proxy_service` dispatches to gRPC or Clash REST based on the active kernel.
- **Mobile (Android)**: Tauri mobile target + Kotlin plugin (`VpnService` / `libbox.aar`); Rust and Kotlin communicate through Tauri plugins, and both platforms share `crates/singbox-core` and `crates/singbox-api`.
- **Storage**: SQLite-backed local persistence for app settings, subscriptions, locale, theme, and update preferences.
- **Build pipeline**: `scripts/tauri-wrapper.mjs` injects target-specific kernel resources before `tauri dev/build`; Android project setup and libbox builds are handled by `scripts/setup-android-project.mjs` and `scripts/build-android-libbox.sh`.

## Supported Subscription Formats

| Format | Input | Notes |
| --- | --- | --- |
| sing-box JSON | Raw JSON config | Parses top-level `outbounds` |
| Clash / Mihomo YAML | YAML subscription | Native YAML on desktop; mobile stays on sing-box with a generated compatible config |
| URI list | `vmess://`, `vless://`, `trojan://`, `ss://`, `hysteria2://`, `tuic://`, `anytls://` | Supports one or multiple nodes |

Node types supported by the sing-box config generator currently include `vless`, `vmess`, `trojan`, `shadowsocks`, `shadowsocksr`, `socks`, `http`, `hysteria2`, `tuic`, and `anytls`; Mihomo native subscriptions preserve their own nodes and protocols, while fallback compilation supports VMess / VLESS / Trojan / Shadowsocks / Hysteria / Hysteria2 / TUIC / AnyTLS / SOCKS / HTTP / WireGuard / Snell.

## Quick Start

1. Download the desktop package or Android APK from [GitHub Releases](https://github.com/xinggaoya/sing-box-windows/releases).
2. Import a subscription on the **Subscription** page.
3. Pick a node on the **Proxy** page; on desktop choose sing-box or Mihomo under **Settings → Kernel**.
4. Start the kernel from **Home** (connect the VPN on Android) and verify traffic or connections in the related pages.

## Screenshots

<div align="center">
  <img src="docs/image.png" alt="Sing-Box GUI Client Interface" width="880">
  <p><em>Main interface with proxy, runtime state, and navigation views</em></p>
</div>

## Development

```bash
# Install dependencies
pnpm install

# Recommended on first setup; dev/build also auto-fetches when missing
pnpm kernel:fetch

# Start desktop development
pnpm tauri dev

# Frontend checks
pnpm type-check
pnpm lint

# Backend checks
cd src-tauri && cargo clippy && cargo test

# Build release bundles
pnpm tauri build

# Android (Tauri mobile target; prerequisites and signing: docs/development.md, docs/release-playbook.md)
pnpm android:setup     # initialize / rebuild the Android project (repeatable)
pnpm android:libbox    # build libbox.aar (Linux/macOS host)
pnpm android:dev       # debug on a real device
pnpm android:build     # build APK / AAB
```

## Local Data Directory

All data stays on the local machine.

- **Windows**: `%LOCALAPPDATA%\sing-box-windows\`
- **Linux**: `~/.local/share/sing-box-windows/`
- **macOS**: `~/Library/Application Support/sing-box-windows/`
- **Android**: app-private directory `/data/user/0/cn.moncn.sing_box_windows/` (system-managed, removed on uninstall)

The directory typically contains the SQLite database, generated configs, logs, backups, and downloaded kernel metadata.

## Documentation

- [Chinese README](README.zh.md)
- [Development Guide](docs/development.md)
- [Multi-kernel Architecture](docs/multi-kernel-architecture.md)
- [Mobile Platform Extension](docs/mobile-platform-extension.md)
- [Release Playbook](docs/release-playbook.md)
- [I18n Guide](docs/i18n.md)
- [Changelog](docs/CHANGELOG.md)

## Contributing

Issues and pull requests are welcome.

1. Report bugs in [Issues](https://github.com/xinggaoya/sing-box-windows/issues)
2. Propose ideas in [Discussions](https://github.com/xinggaoya/sing-box-windows/discussions)
3. Keep changes aligned with existing architecture and quality gates

## Acknowledgments

- [Sing-Box](https://github.com/SagerNet/sing-box)
- [Mihomo](https://github.com/MetaCubeX/mihomo)
- [Tauri](https://tauri.app/)
- [Vue.js](https://vuejs.org/)
- [Naive UI](https://www.naiveui.com/)
- [Vite](https://vitejs.dev/)

---

<div align="center">
  <p><strong>Built with ❤️ by XingGao</strong></p>
  <p>
    <strong>Disclaimer:</strong> This project is for learning and communication purposes only. Please comply with local laws and regulations.
  </p>
</div>
