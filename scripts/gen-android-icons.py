#!/usr/bin/env python3
"""从品牌规格生成 Android 启动器图标（`src-tauri/mobile/android-res/`）。

为什么不用 `pnpm tauri icon`：
- 它生成的 adaptive icon **前景占满画布**，而系统只保留中心
  66/108（约 61%）的安全区 —— 图形会被裁掉两端（实机现象）；
- 本版本 CLI 的 `android_fg_scale` 参数实测不生效。

所以这里自己按 Android 规范重采样：
- adaptive 前景：只有白色 S 图形，缩到画布的 52%，透明背景
  （用户可见的是「品牌色底 + 居中图形」，在圆形 / 方形 / 水滴遮罩下都不裁切）；
- legacy 图标：完整徽标（品牌色圆角方章 + 白色 S），给个别启动器兜底。

图形本身来自 `scripts/brand_spec.py`，与桌面 / Web 图标同一份几何。

前置：`pip install pillow`（仅重新生成图标时需要，产物已入库）。
用法：python scripts/gen-android-icons.py
"""

from __future__ import annotations

import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "scripts"))

from brand_spec import (  # noqa: E402
    BRAND,
    CANVAS,
    badge_ops,
    fit_ops,
    mark_ops,
    render_png,
    rounded_badge_ops,
)

TARGET = REPO / "src-tauri" / "mobile" / "android-res"

# adaptive icon：108dp 画布，按密度换算像素
FOREGROUND_SIZES = {"mdpi": 108, "hdpi": 162, "xhdpi": 216, "xxhdpi": 324, "xxxhdpi": 432}
# legacy launcher：48dp ~ 192dp
LAUNCHER_SIZES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}

# 安全区是 66/108 ≈ 61%；取 52% 留一点余量，视觉重量与 legacy 图标接近
FOREGROUND_FILL = 0.52


def make_foreground(size: int):
    """adaptive 前景层：透明底 + 居中图形。

    前景层会与 `ic_launcher_background`（品牌色）叠加，因此图形必须是
    白色、且只占安全区的一部分。直接在母版坐标系里缩放，避免「先渲染
    再裁剪重采样」带来的边缘损失。
    """
    return render_png(fit_ops(mark_ops(), size=CANVAS * FOREGROUND_FILL), size)


def main() -> None:
    for density, size in FOREGROUND_SIZES.items():
        directory = TARGET / f"mipmap-{density}"
        directory.mkdir(parents=True, exist_ok=True)
        make_foreground(size).save(directory / "ic_launcher_foreground.png")

    for density, size in LAUNCHER_SIZES.items():
        directory = TARGET / f"mipmap-{density}"
        directory.mkdir(parents=True, exist_ok=True)
        render_png(badge_ops(), size).save(directory / "ic_launcher.png")
        render_png(rounded_badge_ops(), size).save(directory / "ic_launcher_round.png")

    # adaptive 背景色跟随品牌色（原来是白色，会让白色图形彻底看不见）
    values = TARGET / "values" / "ic_launcher_background.xml"
    values.write_text(
        '<?xml version="1.0" encoding="utf-8"?>\n'
        "<resources>\n"
        f'  <color name="ic_launcher_background">{BRAND.upper()}</color>\n'
        "</resources>\n",
        encoding="utf-8",
    )

    print(f"[icons] 已生成到 {TARGET.relative_to(REPO)}")


if __name__ == "__main__":
    main()
