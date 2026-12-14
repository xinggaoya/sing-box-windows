#!/usr/bin/env python3
"""生成全部平台图标资产（桌面 / Web / 前端 / 托盘）。

单一事实来源是 `scripts/brand_spec.py` 里的图元与几何常量；本脚本只负责
「按平台规范选择构图与尺寸」，不重新画图。改图形只需改 brand_spec。

产物
----
* `src-tauri/icons/`       Tauri 打包图标（Windows ICO / macOS ICNS / Linux PNG / Store）
* `src-tauri/icons/ios/`   iOS AppIcon 全套（**不透明**，App Store 不许带 alpha）
* `src-tauri/icons/android/`  Tauri 约定的 mipmap（工程初始化时的兜底）
* `src-tauri/icons/tray*.png` 托盘专用图（含 macOS 模板图）
* `src/assets/logo.svg`    前端矢量母版（页头 / README）
* `src/assets/icon.png`    512px 位图（README 与旧引用兜底）
* `public/favicon.ico` / `public/favicon.svg`  浏览器标签页

前置：`pip install pillow`
用法：python scripts/gen-brand-assets.py
"""

from __future__ import annotations

import sys
from pathlib import Path

from PIL import Image

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "scripts"))

from brand_spec import (  # noqa: E402
    BRAND,
    CANVAS,
    INSET_DESKTOP,
    INSET_MACOS,
    badge_ops,
    render_png,
    render_svg,
    rounded_badge_ops,
    tray_ops,
    tray_template_ops,
)

ICONS = REPO / "src-tauri" / "icons"
ANDROID_ICONS = ICONS / "android"
IOS_ICONS = ICONS / "ios"
ASSETS = REPO / "src" / "assets"
PUBLIC = REPO / "public"

# Android adaptive icon：108dp 画布，按密度换算像素
ANDROID_FOREGROUND = {
    "mdpi": 108,
    "hdpi": 162,
    "xhdpi": 216,
    "xxhdpi": 324,
    "xxxhdpi": 432,
}
ANDROID_LAUNCHER = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}

# iOS AppIcon 规格（文件名沿用 tauri icon 的产物，便于直接替换）
IOS_SIZES = {
    "AppIcon-20x20@1x.png": 20,
    "AppIcon-20x20@2x.png": 40,
    "AppIcon-20x20@2x-1.png": 40,
    "AppIcon-20x20@3x.png": 60,
    "AppIcon-29x29@1x.png": 29,
    "AppIcon-29x29@2x.png": 58,
    "AppIcon-29x29@2x-1.png": 58,
    "AppIcon-29x29@3x.png": 87,
    "AppIcon-40x40@1x.png": 40,
    "AppIcon-40x40@2x.png": 80,
    "AppIcon-40x40@2x-1.png": 80,
    "AppIcon-40x40@3x.png": 120,
    "AppIcon-60x60@2x.png": 120,
    "AppIcon-60x60@3x.png": 180,
    "AppIcon-76x76@1x.png": 76,
    "AppIcon-76x76@2x.png": 152,
    "AppIcon-83.5x83.5@2x.png": 167,
    "AppIcon-512@2x.png": 1024,
}

# Windows Store / MSIX 磁贴
STORE_LOGOS = {
    "Square30x30Logo.png": 30,
    "Square44x44Logo.png": 44,
    "Square71x71Logo.png": 71,
    "Square89x89Logo.png": 89,
    "Square107x107Logo.png": 107,
    "Square142x142Logo.png": 142,
    "Square150x150Logo.png": 150,
    "Square284x284Logo.png": 284,
    "Square310x310Logo.png": 310,
    "StoreLogo.png": 50,
}

ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]


def opaque_square(ops, size: int, color: str = BRAND) -> Image.Image:
    """不透明方形（iOS / Windows 磁贴）：系统自己会加圆角遮罩。"""
    return render_png(ops, size, background=color)


def write_png(image: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(path)


def build_desktop() -> None:
    """Windows / Linux / macOS 桌面图标。"""
    desktop = badge_ops(inset=CANVAS * INSET_DESKTOP)
    macos = badge_ops(inset=CANVAS * INSET_MACOS)

    for name, size in (
        ("32x32.png", 32),
        ("64x64.png", 64),
        ("128x128.png", 128),
        ("128x128@2x.png", 256),
    ):
        write_png(render_png(desktop, size), ICONS / name)

    # Linux 的 icon.png 走同一份构图；1024 也让 README / 商店详情清晰
    write_png(render_png(desktop, 1024), ICONS / "icon.png")

    # 多尺寸 ICO：每一档单独渲染，避免从大图缩放导致 16px 发虚
    ico_frames = {size: render_png(desktop, size) for size in ICO_SIZES}
    ico_frames[256].save(
        ICONS / "icon.ico",
        format="ICO",
        sizes=[(size, size) for size in ICO_SIZES],
        append_images=[ico_frames[size] for size in ICO_SIZES if size != 256],
    )

    # ICNS：Pillow 按 append_images 里的尺寸取图，一次写入 32~1024 全档
    icns_sizes = [32, 64, 128, 256, 512, 1024]
    icns_frames = [render_png(macos, size) for size in icns_sizes]
    icns_frames[-1].save(
        ICONS / "icon.icns",
        format="ICNS",
        append_images=icns_frames[:-1],
    )

    # Windows Store / MSIX 磁贴：不透明品牌色底
    for name, size in STORE_LOGOS.items():
        write_png(opaque_square(desktop, size), ICONS / name)


def build_tray() -> None:
    """托盘专用图：小尺寸可辨 + macOS 模板图。"""
    tray = tray_ops()
    write_png(render_png(tray, 64), ICONS / "tray.png")
    # macOS 模板图：44px = 22pt @2x，图形占画布 70%
    write_png(render_png(tray_template_ops(), 44), ICONS / "tray-template.png")


def build_android() -> None:
    """Tauri 约定目录下的 mipmap（`tauri android init` 的兜底来源）。

    正式来源仍是 `src-tauri/mobile/android-res/`，由
    `python scripts/gen-android-icons.py` 生成；这里保持一致即可。
    """
    for density, size in ANDROID_LAUNCHER.items():
        directory = ANDROID_ICONS / f"mipmap-{density}"
        write_png(render_png(badge_ops(), size), directory / "ic_launcher.png")
        write_png(render_png(rounded_badge_ops(), size), directory / "ic_launcher_round.png")
    for density, size in ANDROID_FOREGROUND.items():
        directory = ANDROID_ICONS / f"mipmap-{density}"
        foreground = render_png(badge_ops(), size)
        write_png(foreground, directory / "ic_launcher_foreground.png")


def build_ios() -> None:
    """iOS AppIcon：必须不透明（App Store 会拒绝带 alpha 的图）。"""
    ops = badge_ops(inset=CANVAS * INSET_MACOS)
    for name, size in IOS_SIZES.items():
        write_png(opaque_square(ops, size), IOS_ICONS / name)


def build_web_and_frontend() -> None:
    """前端母版与浏览器图标。"""
    badge = badge_ops()
    write_png(render_png(badge, 512), ASSETS / "icon.png")
    (ASSETS / "logo.svg").write_text(render_svg(badge), encoding="utf-8")

    (PUBLIC / "favicon.svg").write_text(render_svg(badge), encoding="utf-8")

    frames = {size: render_png(badge, size) for size in (16, 32, 48, 64)}
    frames[64].save(
        PUBLIC / "favicon.ico",
        format="ICO",
        sizes=[(size, size) for size in (16, 32, 48)],
        append_images=[frames[16], frames[32], frames[48]],
    )


def main() -> None:
    build_desktop()
    build_tray()
    build_android()
    build_ios()
    build_web_and_frontend()
    print("[brand] 图标资产已生成")
    for folder in (ICONS, ASSETS, PUBLIC):
        print(f"  - {folder.relative_to(REPO)}")


if __name__ == "__main__":
    main()
