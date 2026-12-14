# 品牌资产（Logo / 图标 / 托盘）

## 结论先行

**图形的唯一事实来源是 `scripts/brand_spec.py`。** 所有平台的图标都由它生成，
不要手工改 `src-tauri/icons/`、`src/assets/logo.svg`、`public/favicon.*`
或 `src-tauri/mobile/android-res/` 下的任何文件 —— 下次重新生成会全部覆盖。

```bash
python scripts/gen-brand-assets.py     # 桌面 / Web / 前端 / 托盘
python scripts/gen-android-icons.py     # Android 启动器（含 adaptive 背景色）
# 或一次跑完
pnpm brand:icons
```

前置：`pip install pillow`。产物已入库，日常开发不需要重跑。

## 图形语言

| 项 | 取值 |
| --- | --- |
| 品牌色 | `#4f46e5`（靛蓝，与前端 Indigo 设计系统的默认强调色同源） |
| 图形色 | `#ffffff` |
| 构图 | 品牌色圆角方章 + 白色「S」单字标（`B = 0.227 × 边长`） |
| 允许的图元 | 圆角矩形 / 圆 / 椭圆弧 / 直线 |
| 禁止 | 黑底、灰底、渐变、投影、发光、3D、纹理 |

「S」不是字体：上下两个椭圆碗按 `sin θ = 2ry / d` 求衔接角，两段弧与中间
斜笔**切线连续**，因此放大到任意尺寸都不会出现折角（推导见
`s_monogram_ops` 的 docstring）。

## 各平台构图

| 目标 | 产物 | 构图 |
| --- | --- | --- |
| Windows ICO | `src-tauri/icons/icon.ico` | 5.5% 留白；16/24/32/48/64/128/256 逐档单独栅格化（不靠缩放） |
| macOS ICNS | `src-tauri/icons/icon.icns` | 9.4% 留白（贴合 HIG 的内容网格）；32~1024 全档 |
| Linux PNG | `src-tauri/icons/icon.png` / `32x32.png` 等 | 5.5% 留白，透明底 |
| Windows 磁贴 | `Square*Logo.png` / `StoreLogo.png` | 不透明品牌色底（系统自己加遮罩） |
| iOS AppIcon | `src-tauri/icons/ios/*.png` | **不透明**（App Store 拒绝带 alpha 的图），9.4% 留白 |
| Android adaptive | `mobile/android-res/mipmap-*/ic_launcher_foreground.png` | 仅白色图形，占 108dp 画布的 46%（安全区 61%，留余量） |
| Android 背景 | `mobile/android-res/values/ic_launcher_background.xml` | `#4F46E5`（原为白色，与白色图形叠加会看不见） |
| Android legacy | `mobile/android-res/mipmap-*/ic_launcher[_round].png` | 完整徽标 |
| 托盘（Win/Linux） | `src-tauri/icons/tray.png`（64px） | 3% 留白 + 加粗笔画（88 → 104），16px 下不糊 |
| 托盘（macOS） | `src-tauri/icons/tray-template.png` | 只有 alpha 的模板图，系统按菜单栏明暗着色 |
| 前端 / 浏览器 | `src/assets/logo.svg`、`public/favicon.svg`、`public/favicon.ico` | 与母版 1:1 |

## 托盘图标为什么不用安装包图标

`app.default_window_icon()` 取的是 tauri-build 塞进可执行文件的那一档
（通常 32 或 256），高 DPI 下被系统放大后发虚；而且安装包图标的留白是按
桌面图标优化的，缩到 16px 会显得又小又空。

托盘改用**专用位图**（`desktop/tray/icon.rs` 里 `include_bytes!`）：

- Windows / Linux：品牌色徽标 + 加粗笔画，系统代理（红）与 TUN（紫）
  仍按原逻辑按明度重着色 —— 模式提示不丢。
- macOS：`icon_templated` 模板图。彩色方块在菜单栏里很跳，也不符合平台
  习惯；代价是模式色提示失效，模式信息改由菜单与 tooltip 承载。

模板图按 22pt 设计：`tray-template.png` 给 44px（@2x），图形占画布 70%。

## 注意事项

- iOS 图标必须不透明。`gen-brand-assets.py` 用 `background=BRAND` 渲染，
  不要改成透明底。
- Android adaptive 前景层不能放品牌色底板 —— 它会被叠加在
  `ic_launcher_background` 之上，两层同色的话图形就消失了。
- 改动 `brand_spec.py` 后两个脚本都要重跑（`gen-brand-assets.py` 会顺手
  同步 `src-tauri/icons/android/` 里的兜底 mipmap）。
- `src-tauri/gen/android/` 是 `tauri android init` 的生成物，不在这里维护；
  `scripts/setup-android-project.mjs` 会把 `src-tauri/mobile/android-res/`
  注入进去。
