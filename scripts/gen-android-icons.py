#!/usr/bin/env python3
"""从项目 Logo 生成 Android 启动器图标。

为什么不用 `pnpm tauri icon`：
- 它生成的 adaptive icon **前景占满画布**，而系统只保留中心
  66/108（约 61%）的安全区 —— 树会被裁掉上下两端（实机现象）；
- 本版本 CLI 的 `android_fg_scale` 参数实测不生效。

所以这里自己按 Android 规范重采样：
- adaptive 前景：内容缩到画布的 58%，居中，透明背景；
- legacy 图标：内容 70%，白色圆角/圆形背景（minSdk 29 起其实都用
  adaptive，这两张只给个别启动器兜底）。

前置：`pip install pillow`（仅重新生成图标时需要，产物已入库）。
用法：python scripts/gen-android-icons.py
"""

from __future__ import annotations

import os
from pathlib import Path

from PIL import Image, ImageDraw

REPO = Path(__file__).resolve().parent.parent
SOURCE = REPO / "src" / "assets" / "icon.png"
TARGET = REPO / "src-tauri" / "mobile" / "android-res"

# adaptive icon：108dp 画布，按密度换算像素
FOREGROUND_SIZES = {"mdpi": 108, "hdpi": 162, "xhdpi": 216, "xxhdpi": 324, "xxxhdpi": 432}
# legacy launcher：48dp ~ 192dp
LAUNCHER_SIZES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}

# 安全区 66/108 ≈ 61%，取 58% 留一点余量
FOREGROUND_FILL = 0.58
# legacy 图标系统会加圆角遮罩，留边距避免四角被裁
LAUNCHER_FILL = 0.70
ROUND_FILL = 0.62


def load_source() -> Image.Image:
    image = Image.open(SOURCE).convert("RGBA")
    bbox = image.getchannel("A").getbbox()
    if bbox is None:
        raise SystemExit("源图是空白的")
    return image.crop(bbox)


def scaled(logo: Image.Image, canvas: int, fill: float) -> Image.Image:
    """把 logo 按高度缩放到画布的 fill，并居中。"""
    ratio = (canvas * fill) / logo.height
    size = (max(1, round(logo.width * ratio)), max(1, round(logo.height * ratio)))
    return logo.resize(size, Image.LANCZOS)


def paste_center(base: Image.Image, layer: Image.Image) -> None:
    x = (base.width - layer.width) // 2
    y = (base.height - layer.height) // 2
    base.alpha_composite(layer, (x, y))


def make_foreground(logo: Image.Image, size: int) -> Image.Image:
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    paste_center(canvas, scaled(logo, size, FOREGROUND_FILL))
    return canvas


def make_launcher(logo: Image.Image, size: int, *, circle: bool) -> Image.Image:
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(canvas)
    if circle:
        draw.ellipse((0, 0, size - 1, size - 1), fill=(255, 255, 255, 255))
        fill = ROUND_FILL
    else:
        draw.rounded_rectangle(
            (0, 0, size - 1, size - 1), radius=round(size * 0.22), fill=(255, 255, 255, 255)
        )
        fill = LAUNCHER_FILL
    paste_center(canvas, scaled(logo, size, fill))
    return canvas


def main() -> None:
    logo = load_source()

    for density, size in FOREGROUND_SIZES.items():
        directory = TARGET / f"mipmap-{density}"
        directory.mkdir(parents=True, exist_ok=True)
        make_foreground(logo, size).save(directory / "ic_launcher_foreground.png")

    for density, size in LAUNCHER_SIZES.items():
        directory = TARGET / f"mipmap-{density}"
        directory.mkdir(parents=True, exist_ok=True)
        make_launcher(logo, size, circle=False).save(directory / "ic_launcher.png")
        make_launcher(logo, size, circle=True).save(directory / "ic_launcher_round.png")

    print(f"[icons] 已生成到 {os.path.relpath(TARGET, REPO)}")


if __name__ == "__main__":
    main()
