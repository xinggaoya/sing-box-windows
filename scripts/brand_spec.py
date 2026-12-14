"""品牌图形规格 —— 图标资产（SVG / PNG / ICO / ICNS）的单一事实来源。

为什么要有这个模块
------------------
Windows 任务栏、macOS Dock、Linux 菜单、Android 启动器、浏览器 favicon
用的是同一套图形；如果每个平台各画各的，迟早漂移。
所以这里只描述**图元**（圆角矩形 / 圆 / 多边形 / 描边 / 椭圆弧），
再由两个渲染器消费同一组图元与同一组坐标常量：

* ``render_svg``  → 矢量母版（前端用、构建期可再栅格化）
* ``render_png``  → 位图（ICO / ICNS / 各密度 PNG）

两边输出必然一致，不会出现「矢量改了、位图没改」。

图形语言
--------
* 纯色块 + 纯色图形，**不使用黑底 / 灰底**，也不使用渐变、投影、发光。
* 圆角方章（squircle）承载品牌色，白色图形居中，最小可辨尺寸 16px。
* 图形只用圆、椭圆弧、直线三类图元，保证小尺寸下不糊。

用法::

    python scripts/gen-brand-assets.py      # 生成全部平台资产
"""

from __future__ import annotations

import math
from dataclasses import dataclass, replace
from typing import Callable, Sequence

from PIL import Image, ImageDraw

# --------------------------------------------------------------------------
# 品牌常量
# --------------------------------------------------------------------------

CANVAS = 1024
"""母版画布边长（1024 = iOS/Android 图标规范的上限）。"""

CENTER = CANVAS / 2

BRAND = "#4f46e5"
"""品牌主色：靛蓝，与前端 Indigo 设计系统、默认强调色同源。"""

INK = "#ffffff"
"""图形色：白（与品牌色形成高对比，小尺寸下不糊）。"""

BADGE_RADIUS = 232
"""圆角方章的圆角半径（约 0.227 × 边长，接近 iOS squircle 观感）。"""

# 各平台的构图留白（相对画布边长的比例）。
# macOS HIG 要求图标内容留出四周留白；Windows 任务栏 / Linux 菜单可以更满。
INSET_DESKTOP = 0.055
INSET_MACOS = 0.094
INSET_TRAY = 0.03


# --------------------------------------------------------------------------
# 图元
# --------------------------------------------------------------------------


@dataclass(frozen=True)
class RRect:
    """圆角矩形（品牌色底板）。"""

    x: float
    y: float
    w: float
    h: float
    r: float
    fill: str


@dataclass(frozen=True)
class Circle:
    """整圆（节点、圆头端点）。"""

    cx: float
    cy: float
    r: float
    fill: str


@dataclass(frozen=True)
class Poly:
    """任意多边形（箭头、折线、带状描边）。"""

    points: tuple[tuple[float, float], ...]
    fill: str


@dataclass(frozen=True)
class Stroke:
    """等宽描边（沿中心线生成带状多边形，端点圆头）。"""

    points: tuple[tuple[float, float], ...]
    width: float
    fill: str
    cap: bool = True


@dataclass(frozen=True)
class ArcBand:
    """椭圆弧描边。

    ``rx`` / ``ry`` 为椭圆半径（``rx == ry`` 即圆弧）；
    ``a0`` / ``a1`` 为起止角（度，0° 指向 +x，90° 指向 +y，即 y 轴向下）；
    ``ccw=True`` 表示沿角度递减方向扫掠（视觉上逆时针）。
    """

    cx: float
    cy: float
    rx: float
    ry: float
    width: float
    a0: float
    a1: float
    fill: str
    ccw: bool = True
    cap: bool = True


Op = RRect | Circle | Poly | Stroke | ArcBand


# --------------------------------------------------------------------------
# 变换与测量（各平台构图靠这两个函数复用同一套几何）
# --------------------------------------------------------------------------


def _map(op: Op, fn: Callable[[float, float], tuple[float, float]], scale: float) -> Op:
    """对单个图元做「点坐标 → 新坐标」的映射。"""
    if isinstance(op, RRect):
        x, y = fn(op.x, op.y)
        return replace(op, x=x, y=y, w=op.w * scale, h=op.h * scale, r=op.r * scale)
    if isinstance(op, Circle):
        cx, cy = fn(op.cx, op.cy)
        return replace(op, cx=cx, cy=cy, r=op.r * scale)
    if isinstance(op, Poly):
        return replace(op, points=tuple(fn(x, y) for x, y in op.points))
    if isinstance(op, Stroke):
        return replace(
            op, points=tuple(fn(x, y) for x, y in op.points), width=op.width * scale
        )
    if isinstance(op, ArcBand):
        cx, cy = fn(op.cx, op.cy)
        return replace(
            op,
            cx=cx,
            cy=cy,
            rx=op.rx * scale,
            ry=op.ry * scale,
            width=op.width * scale,
        )
    raise TypeError(f"不支持的图元：{type(op)!r}")


def transform_ops(
    ops: Sequence[Op], *, scale: float = 1.0, dx: float = 0.0, dy: float = 0.0
) -> list[Op]:
    """等比缩放 + 平移（以原点为基准）。"""
    return [_map(op, lambda x, y: (x * scale + dx, y * scale + dy), scale) for op in ops]


def bounds(ops: Sequence[Op]) -> tuple[float, float, float, float]:
    """图形外接矩形 (x0, y0, x1, y1)，按描边展开后的实际轮廓计算。"""
    xs: list[float] = []
    ys: list[float] = []
    for op in ops:
        for item in expand(op):
            if isinstance(item, RRect):
                xs += [item.x, item.x + item.w]
                ys += [item.y, item.y + item.h]
            elif isinstance(item, Circle):
                xs += [item.cx - item.r, item.cx + item.r]
                ys += [item.cy - item.r, item.cy + item.r]
            elif isinstance(item, Poly):
                xs += [point[0] for point in item.points]
                ys += [point[1] for point in item.points]
    if not xs:
        raise ValueError("图形为空")
    return min(xs), min(ys), max(xs), max(ys)


def fit_ops(
    ops: Sequence[Op],
    *,
    size: float,
    cx: float = CENTER,
    cy: float = CENTER,
) -> list[Op]:
    """按最长边把图形缩放到 ``size``，并把外接矩形中心对齐到 (cx, cy)。"""
    x0, y0, x1, y1 = bounds(ops)
    scale = size / max(x1 - x0, y1 - y0)
    gx, gy = (x0 + x1) / 2, (y0 + y1) / 2
    return [
        _map(op, lambda x, y: ((x - gx) * scale + cx, (y - gy) * scale + cy), scale)
        for op in ops
    ]


# --------------------------------------------------------------------------
# 描边 → 带状多边形（两种渲染器共用，保证 SVG 与位图完全一致）
# --------------------------------------------------------------------------

_ARC_SAMPLES = 128
"""弧线采样段数：180° 弧的弦高误差 < 0.05px（1024 母版），够用且不让 SVG 变胖。"""


def _arc_points(
    cx: float, cy: float, rx: float, ry: float, a0: float, a1: float, ccw: bool
) -> list[tuple[float, float]]:
    """采样椭圆弧上的点；``ccw`` 时要求角度递减。"""
    if ccw:
        while a1 >= a0:
            a1 -= 360
        sweep = a0 - a1
    else:
        while a1 <= a0:
            a1 += 360
        sweep = a1 - a0
    step = sweep / _ARC_SAMPLES
    points: list[tuple[float, float]] = []
    for i in range(_ARC_SAMPLES + 1):
        theta = math.radians(a0 - step * i) if ccw else math.radians(a0 + step * i)
        points.append((cx + rx * math.cos(theta), cy + ry * math.sin(theta)))
    return points


def _ribbon(
    points: Sequence[tuple[float, float]], width: float, fill: str, cap: bool
) -> list[Op]:
    """把中心线展开成「左边界 + 右边界」带状多边形（可选圆头端点）。"""
    count = len(points)
    left: list[tuple[float, float]] = []
    right: list[tuple[float, float]] = []
    half = width / 2
    for index, (x, y) in enumerate(points):
        if index == 0:
            dx = points[1][0] - x
            dy = points[1][1] - y
        elif index == count - 1:
            dx = x - points[-2][0]
            dy = y - points[-2][1]
        else:
            dx = points[index + 1][0] - points[index - 1][0]
            dy = points[index + 1][1] - points[index - 1][1]
        length = math.hypot(dx, dy) or 1.0
        nx, ny = -dy / length * half, dx / length * half
        left.append((x + nx, y + ny))
        right.append((x - nx, y - ny))

    result: list[Op] = [Poly(tuple(left + right[::-1]), fill)]
    if cap:
        result.append(Circle(points[0][0], points[0][1], half, fill))
        result.append(Circle(points[-1][0], points[-1][1], half, fill))
    return result


def expand(op: Op) -> list[Op]:
    """把图元展开成可被 Pillow 直接绘制的图元（描边 → 多边形 + 圆头）。"""
    if isinstance(op, Stroke):
        return _ribbon(op.points, op.width, op.fill, op.cap)
    if isinstance(op, ArcBand):
        centerline = _arc_points(op.cx, op.cy, op.rx, op.ry, op.a0, op.a1, op.ccw)
        return _ribbon(centerline, op.width, op.fill, op.cap)
    return [op]


# --------------------------------------------------------------------------
# SVG 渲染
# --------------------------------------------------------------------------


def _fmt(value: float) -> str:
    return f"{value:.2f}".rstrip("0").rstrip(".") or "0"


def op_to_svg(op: Op) -> str:
    if isinstance(op, RRect):
        return (
            f'<rect x="{_fmt(op.x)}" y="{_fmt(op.y)}" width="{_fmt(op.w)}" '
            f'height="{_fmt(op.h)}" rx="{_fmt(op.r)}" fill="{op.fill}" />'
        )
    if isinstance(op, Circle):
        return (
            f'<circle cx="{_fmt(op.cx)}" cy="{_fmt(op.cy)}" r="{_fmt(op.r)}" '
            f'fill="{op.fill}" />'
        )
    if isinstance(op, Poly):
        head = f"M{_fmt(op.points[0][0])},{_fmt(op.points[0][1])}"
        body = "".join(f" L{_fmt(x)},{_fmt(y)}" for x, y in op.points[1:])
        return f'<path d="{head}{body} Z" fill="{op.fill}" />'
    raise TypeError(f"不支持的图元：{type(op)!r}")


def render_svg(ops: Sequence[Op], *, background: str | None = None) -> str:
    """输出 SVG 文档（默认透明背景）。"""
    parts: list[str] = []
    if background:
        parts.append(
            f'<rect x="0" y="0" width="{CANVAS}" height="{CANVAS}" fill="{background}" />'
        )
    for op in ops:
        for item in expand(op):
            parts.append(op_to_svg(item))
    body = "\n  ".join(parts)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {CANVAS} {CANVAS}" '
        f'width="{CANVAS}" height="{CANVAS}">\n  {body}\n</svg>\n'
    )


# --------------------------------------------------------------------------
# PNG 渲染
# --------------------------------------------------------------------------

_SUPERSAMPLE = 4


def render_png(
    ops: Sequence[Op],
    size: int,
    *,
    background: str | None = None,
) -> Image.Image:
    """输出 RGBA PNG（4 倍超采样后缩放，边缘平滑）。"""
    canvas_size = size * _SUPERSAMPLE
    scale = canvas_size / CANVAS
    image = Image.new("RGBA", (canvas_size, canvas_size), (0, 0, 0, 0))
    if background:
        ImageDraw.Draw(image).rectangle(
            (0, 0, canvas_size - 1, canvas_size - 1), fill=background
        )

    draw = ImageDraw.Draw(image)
    for op in ops:
        for item in expand(op):
            if isinstance(item, RRect):
                draw.rounded_rectangle(
                    (
                        item.x * scale,
                        item.y * scale,
                        (item.x + item.w) * scale,
                        (item.y + item.h) * scale,
                    ),
                    radius=item.r * scale,
                    fill=item.fill,
                )
            elif isinstance(item, Circle):
                cx, cy, r = item.cx * scale, item.cy * scale, item.r * scale
                draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill=item.fill)
            elif isinstance(item, Poly):
                draw.polygon([(x * scale, y * scale) for x, y in item.points], fill=item.fill)
    return image.resize((size, size), Image.LANCZOS)


# --------------------------------------------------------------------------
# 图形：S 单字标
# --------------------------------------------------------------------------


def s_monogram_ops(
    *,
    fill: str = INK,
    rx: float = 150,
    ry: float = 108,
    stroke: float = 88,
    gap: float = 250,
    terminal_top: float = -32,
    terminal_bottom: float = 148,
) -> list[Op]:
    """构造「S」字形。

    几何推导：上下两个**椭圆**碗（上碗 C1、下碗 C2）各画一段弧，
    衔接角满足 ``sin θ = 2ry / d`` —— 此时上下两段弧与中间笔画
    **切线连续**，不会出现折角。上碗从右上终端逆时针扫过顶/左，
    下碗从右上侧顺时针扫过右/底，中间用一笔斜线连接 —— 正是 S 的拓扑。
    """
    c1 = (CENTER, CENTER - gap / 2)
    c2 = (CENTER, CENTER + gap / 2)
    sin_theta = 2 * ry / gap
    theta_joint = math.pi - math.asin(sin_theta)
    theta_lower = theta_joint - math.pi
    joint_top = (
        c1[0] + rx * math.cos(theta_joint),
        c1[1] + ry * math.sin(theta_joint),
    )
    joint_bottom = (
        c2[0] + rx * math.cos(theta_lower),
        c2[1] + ry * math.sin(theta_lower),
    )
    return [
        ArcBand(
            c1[0],
            c1[1],
            rx,
            ry,
            stroke,
            terminal_top,
            math.degrees(theta_joint),
            fill,
        ),
        Stroke((joint_top, joint_bottom), stroke, fill),
        ArcBand(
            c2[0],
            c2[1],
            rx,
            ry,
            stroke,
            math.degrees(theta_lower),
            terminal_bottom,
            fill,
            ccw=False,
        ),
    ]


def mark_ops(*, ink_color: str = INK) -> list[Op]:
    """只有图形（透明底），用于 Android adaptive 前景层与 macOS 模板图标。"""
    return list(s_monogram_ops(fill=ink_color))


def badge_ops(
    *,
    badge_color: str = BRAND,
    ink_color: str = INK,
    inset: float = 0.0,
    ink_ratio: float = 1.0,
    stroke: float = 88,
) -> list[Op]:
    """完整徽标：品牌色圆角方章 + 白色 S。

    ``inset`` 为四周留白（母版单位），``ink_ratio`` 控制图形相对底板的占比，
    ``stroke`` 用于小尺寸变体加粗笔画。
    """
    side = CANVAS - 2 * inset
    radius = BADGE_RADIUS * side / CANVAS
    ops: list[Op] = [RRect(inset, inset, side, side, radius, badge_color)]
    mark = s_monogram_ops(fill=ink_color, stroke=stroke)
    # 图形在母版里占 554 高，按底板边长的一半再放大一点，视觉更饱满
    target = side * 0.575 * ink_ratio
    ops += fit_ops(mark, size=target)
    return ops


def rounded_badge_ops(*, badge_color: str = BRAND, ink_color: str = INK) -> list[Op]:
    """圆形徽标：给 Android 的 legacy「圆形图标」槽位用。

    圆槽位会被启动器再套一层圆形遮罩，方形底板在里面会被切掉四角，
    所以这里直接用正圆底板。
    """
    return [
        Circle(CENTER, CENTER, CENTER, badge_color),
        *fit_ops(s_monogram_ops(fill=ink_color), size=CANVAS * 0.575),
    ]


def tray_ops() -> list[Op]:
    """托盘专用构图：留白更小、笔画更粗，保证 16px 下不糊。"""
    return badge_ops(inset=CANVAS * INSET_TRAY, ink_ratio=1.1, stroke=104)


def tray_template_ops() -> list[Op]:
    """macOS 菜单栏模板图（只用 alpha，系统负责着色）。

    菜单栏图标按 22pt 绘制，内容约占 16pt；这里把图形放到画布的 70%，
    在 @2x 的 44px 画布上约 31px，视觉重量与系统图标一致。
    """
    return fit_ops(mark_ops(), size=CANVAS * 0.70)
