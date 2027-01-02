<div align="center">
  <img src="src/assets/icon.png" alt="Sing-Box GUI Client" width="120" height="120">

  <h1>Sing-Box Windows</h1>

  <p>
    <strong>A cross-platform sing-box GUI client for Windows, Linux, and macOS built with Tauri 2 + Vue 3</strong>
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
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-blue?style=for-the-badge&logo=tauri" alt="Platform">
    <img src="https://img.shields.io/badge/stack-Tauri%202%20%2B%20Vue%203-purple?style=for-the-badge" alt="Stack">
    <img src="https://img.shields.io/badge/license-MIT-green?style=for-the-badge" alt="License">
  </p>
</div>

---

## Overview

Sing-Box Windows is a modern desktop client built around the sing-box core. It provides a cleaner workflow for importing subscriptions, switching proxy modes, inspecting runtime state, and managing desktop integration across Windows, Linux, and macOS.

> Android users can also check [sing-box-windows-android](https://github.com/xinggaoya/sing-box-windows-android).

## Features

- **Subscription import**: Supports sing-box JSON, Clash/Mihomo YAML, and URI list input (including `tuic://` and `anytls://`).
- **Dual kernels**: Install, configure, and switch between sing-box and Mihomo; Clash/Mihomo subscriptions run as native YAML, while legacy subscriptions get a generated compatible copy.
- **Proxy modes**: Switch between system proxy, TUN mode, and manual mode.
- **Runtime visibility**: Monitor traffic, active connections, rules, logs, and memory in real time, with group latency tests (plus per-node tests on Mihomo) and network quality tests.
- **Kernel management**: Built-in dual-kernel resources, version download, manual import, and startup self-healing.
- **Desktop integration**: Tray mode, auto-start, hide-to-tray on autostart, lightweight mode (destroy the main window on close), update checks, and window state persistence.
- **Reliability tools**: Backup/restore, subscription rollback, update channels, self-heal restart logic, and structured startup diagnostics with actionable failure hints.
- **Settings navigation**: Tabbed settings grouped by use case (basic preferences, kernel, network/advanced, maintenance, about).
- **Localization**: Built-in `zh-CN`, `en-US`, `ja-JP`, and `ru-RU`.

## Architecture

- **Frontend**: Vue 3 + TypeScript + Pinia + Vue Router + Vue I18n + Naive UI.
- **Bridge layer**: Tauri `invoke` commands for request/response, Tauri events for runtime updates.
- **Backend**: Rust + Tauri 2, with modules split into `shared` (shared by desktop and mobile), `desktop`, `mobile`, and `constants`.
- **Storage**: SQLite-backed local persistence for app settings, subscriptions, locale, theme, and update preferences.
- **Build pipeline**: `scripts/tauri-wrapper.mjs` injects target-specific kernel resources before `tauri dev/build`.

## Supported Subscription Formats

| Format | Input | Notes |
| --- | --- | --- |
| sing-box JSON | Raw JSON config | Parses top-level `outbounds` |
| Clash / Mihomo YAML | YAML subscription | Runs as native YAML; only legacy/non-Clash sources fall back to conversion |
| URI list | `vmess://`, `vless://`, `trojan://`, `ss://`, `hysteria2://`, `tuic://`, `anytls://` | Supports one or multiple nodes |

Supported node types currently include `vless`, `vmess`, `trojan`, `shadowsocks`, `shadowsocksr`, `socks`, `http`, `hysteria2`, `tuic`, and `anytls`.

## Quick Start

1. Download the latest package from [GitHub Releases](https://github.com/xinggaoya/sing-box-windows/releases).
2. Import a subscription on the **Subscription** page.
3. Pick a node on the **Proxy** page; choose sing-box or Mihomo under **Settings → Kernel**.
4. Start the kernel from **Home** and verify traffic or connections in the related pages.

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
```

## Local Data Directory

All data stays on the local machine.

- **Windows**: `%LOCALAPPDATA%\sing-box-windows\`
- **Linux**: `~/.local/share/sing-box-windows/`
- **macOS**: `~/Library/Application Support/sing-box-windows/`

The directory typically contains the SQLite database, generated configs, logs, backups, and downloaded kernel metadata.

## Documentation

- [Chinese README](README.zh.md)
- [Development Guide](docs/development.md)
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
