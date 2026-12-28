"""Generate deterministic AxionCut Studio application icons (.ico for Windows & 512/1024px .png for macOS).

Renders the 'Aether-Blade' emblem: a geometric cut-'A' prism in Aether-Cyan / Electric Blue
with a diagonal Studio-Gold light-cut blade on a deep Slate squircle badge.
Uses Python standard library only (no Pillow/Cairo dependency required for CI or macOS packaging).
"""
import math
import os
import struct
import sys
import zlib

# Canonical geometry in 1024x1024 design coordinates
DESIGN_SIZE = 1024.0

# Part 1: Upper/left 'A' prism (cyan -> blue)
# Cut along a clean diagonal blade line (from ~x=280,y=670 up-right to ~x=820,y=430)
POLY_UPPER_A = [
    (452.0, 178.0),
    (562.0, 178.0),
    (686.0, 444.0),
    (562.0, 498.0),
    (506.0, 366.0),
    (360.0, 720.0),
    (314.0, 830.0),
    (184.0, 830.0),
]

# Part 2: Sliced lower-right leg (shifted cleanly right/down for an unmistakable cut gap)
POLY_LOWER_RIGHT = [
    (616.0, 588.0),
    (742.0, 534.0),
    (856.0, 830.0),
    (714.0, 830.0),
]

# Part 3: Studio-Gold diagonal Aether-Blade light cut passing straight through the gap
POLY_BLADE = [
    (254.0, 682.0),
    (828.0, 434.0),
    (846.0, 464.0),
    (298.0, 704.0),
]


def _clamp01(v: float) -> float:
    return 0.0 if v < 0.0 else (1.0 if v > 1.0 else v)


def _lerp_rgb(
    c0: tuple[float, float, float],
    c1: tuple[float, float, float],
    t: float,
) -> tuple[float, float, float]:
    t = _clamp01(t)
    return (
        c0[0] * (1.0 - t) + c1[0] * t,
        c0[1] * (1.0 - t) + c1[1] * t,
        c0[2] * (1.0 - t) + c1[2] * t,
    )


def _rounded_box_sdf(px: float, py: float, cx: float, cy: float, half_w: float, half_h: float, radius: float) -> float:
    qx = abs(px - cx) - half_w + radius
    qy = abs(py - cy) - half_h + radius
    mx = max(qx, 0.0)
    my = max(qy, 0.0)
    return math.hypot(mx, my) + min(max(qx, qy), 0.0) - radius


def _polygon_sdf(px: float, py: float, poly: list[tuple[float, float]]) -> float:
    """Exact signed distance to a simple closed polygon (negative inside, positive outside)."""
    n = len(poly)
    inside = False
    min_d2 = float("inf")
    j = n - 1
    for i in range(n):
        ax, ay = poly[i]
        bx, by = poly[j]
        ex = bx - ax
        ey = by - ay
        wx = px - ax
        wy = py - ay
        denom = ex * ex + ey * ey
        t = 0.0 if denom == 0.0 else max(0.0, min(1.0, (wx * ex + wy * ey) / denom))
        dx = wx - ex * t
        dy = wy - ey * t
        d2 = dx * dx + dy * dy
        if d2 < min_d2:
            min_d2 = d2
        if (ay > py) != (by > py):
            x_intersect = ax + (py - ay) * (bx - ax) / (by - ay)
            if px < x_intersect:
                inside = not inside
        j = i
    dist = math.sqrt(min_d2)
    return -dist if inside else dist


def _precompute_bounds(poly: list[tuple[float, float]], pad: float) -> tuple[float, float, float, float]:
    xs = [p[0] for p in poly]
    ys = [p[1] for p in poly]
    return (min(xs) - pad, max(xs) + pad, min(ys) - pad, max(ys) + pad)


BOUNDS_UPPER_A = _precompute_bounds(POLY_UPPER_A, 16.0)
BOUNDS_LOWER_RIGHT = _precompute_bounds(POLY_LOWER_RIGHT, 16.0)
BOUNDS_BLADE = _precompute_bounds(POLY_BLADE, 60.0)


def _sample_design(u: float, v: float, aa: float) -> tuple[float, float, float, float]:
    """Evaluate premultiplied RGBA color in [0..255] at design coordinate (u, v)."""
    # Squircle badge: x=48..976, y=48..976, rx=224 -> center 512, half 464
    sd_bg = _rounded_box_sdf(u, v, 512.0, 512.0, 464.0, 464.0, 224.0)
    bg_a = _clamp01(0.5 - sd_bg / aa)
    if bg_a <= 0.0:
        return (0.0, 0.0, 0.0, 0.0)

    # Diagonal Slate gradient (#182235 -> #0b1120)
    diag_t = _clamp01(((u - 48.0) + (v - 48.0)) / (2.0 * 928.0))
    r, g, b = _lerp_rgb((24.0, 34.0, 53.0), (11.0, 17.0, 32.0), diag_t)

    # Subtle ambient radial glow behind the Aether-Blade
    d_cyan = math.hypot((u - 420.0) / 360.0, (v - 380.0) / 360.0)
    glow_cyan = max(0.0, 1.0 - d_cyan)
    glow_cyan = glow_cyan * glow_cyan * 0.14
    r = r * (1.0 - glow_cyan) + 34.0 * glow_cyan
    g = g * (1.0 - glow_cyan) + 211.0 * glow_cyan
    b = b * (1.0 - glow_cyan) + 238.0 * glow_cyan

    # Subtle inner border (#2c3e5a, stroke-width 18 centered slightly inside edge)
    border_d = abs(sd_bg + 9.0) - 9.0
    border_cov = _clamp01(0.5 - border_d / aa)
    if border_cov > 0.0:
        r = r * (1.0 - border_cov * 0.92) + 44.0 * (border_cov * 0.92)
        g = g * (1.0 - border_cov * 0.92) + 62.0 * (border_cov * 0.92)
        b = b * (1.0 - border_cov * 0.92) + 90.0 * (border_cov * 0.92)

    # Soft golden halo around the diagonal cut blade
    x0, x1, y0, y1 = BOUNDS_BLADE
    sd_blade = None
    if x0 <= u <= x1 and y0 <= v <= y1:
        sd_blade = _polygon_sdf(u, v, POLY_BLADE)
        if 0.0 < sd_blade < 52.0:
            halo = (1.0 - sd_blade / 52.0) ** 2.4 * 0.22
            r = r * (1.0 - halo) + 245.0 * halo
            g = g * (1.0 - halo) + 158.0 * halo
            b = b * (1.0 - halo) + 11.0 * halo

    # Part 1: Upper/left 'A' prism (#22d3ee -> #3b82f6)
    x0, x1, y0, y1 = BOUNDS_UPPER_A
    if x0 <= u <= x1 and y0 <= v <= y1:
        sd_a = _polygon_sdf(u, v, POLY_UPPER_A)
        cov_a = _clamp01(0.5 - sd_a / aa)
        if cov_a > 0.0:
            ta = _clamp01(((u - 184.0) / 502.0) * 0.45 + ((v - 178.0) / 652.0) * 0.55)
            cr, cg, cb = _lerp_rgb((34.0, 211.0, 238.0), (59.0, 130.0, 246.0), ta)
            r = r * (1.0 - cov_a) + cr * cov_a
            g = g * (1.0 - cov_a) + cg * cov_a
            b = b * (1.0 - cov_a) + cb * cov_a

    # Part 2: Sliced lower-right leg (#38bdf8 -> #2563eb)
    x0, x1, y0, y1 = BOUNDS_LOWER_RIGHT
    if x0 <= u <= x1 and y0 <= v <= y1:
        sd_lr = _polygon_sdf(u, v, POLY_LOWER_RIGHT)
        cov_lr = _clamp01(0.5 - sd_lr / aa)
        if cov_lr > 0.0:
            tl = _clamp01((v - 534.0) / 296.0)
            cr, cg, cb = _lerp_rgb((56.0, 189.0, 248.0), (37.0, 99.0, 235.0), tl)
            r = r * (1.0 - cov_lr) + cr * cov_lr
            g = g * (1.0 - cov_lr) + cg * cov_lr
            b = b * (1.0 - cov_lr) + cb * cov_lr

    # Part 3: Studio-Gold Aether-Blade (#f59e0b -> #fde047) with crisp negative cut rim
    if sd_blade is not None:
        sd_cut = sd_blade - 10.0
        cov_cut = _clamp01(0.5 - sd_cut / aa)
        if cov_cut > 0.0:
            r = r * (1.0 - cov_cut * 0.96) + 12.0 * (cov_cut * 0.96)
            g = g * (1.0 - cov_cut * 0.96) + 18.0 * (cov_cut * 0.96)
            b = b * (1.0 - cov_cut * 0.96) + 33.0 * (cov_cut * 0.96)

        cov_b = _clamp01(0.5 - sd_blade / aa)
        if cov_b > 0.0:
            tb = _clamp01((u - 254.0) / (846.0 - 254.0))
            cr, cg, cb = _lerp_rgb((245.0, 158.0, 11.0), (253.0, 224.0, 71.0), tb)
            r = r * (1.0 - cov_b) + cr * cov_b
            g = g * (1.0 - cov_b) + cg * cov_b
            b = b * (1.0 - cov_b) + cb * cov_b

    return (r * bg_a, g * bg_a, b * bg_a, bg_a)


def make_png(size: int) -> bytes:
    """Render anti-aliased Aether-Blade emblem (3x3 supersampling on small icon sizes)."""
    w = h = size
    scale = DESIGN_SIZE / float(size)
    aa = max(1.0, scale * 1.15)
    ss = 3 if size <= 64 else (2 if size <= 128 else 1)
    inv_ss = 1.0 / float(ss)
    sample_count = float(ss * ss)

    offsets = [(sx + 0.5) * inv_ss for sx in range(ss)]

    raw = bytearray()
    for y in range(h):
        raw.append(0)  # PNG filter type 0 (None)
        for x in range(w):
            if ss == 1:
                pr, pg, pb, a = _sample_design((x + 0.5) * scale, (y + 0.5) * scale, aa)
            else:
                pr = pg = pb = a = 0.0
                for oy in offsets:
                    v = (y + oy) * scale
                    for ox in offsets:
                        u = (x + ox) * scale
                        sr, sg, sb, sa = _sample_design(u, v, aa * 0.7)
                        pr += sr
                        pg += sg
                        pb += sb
                        a += sa
                pr /= sample_count
                pg /= sample_count
                pb /= sample_count
                a /= sample_count

            if a <= 0.0:
                raw.extend((0, 0, 0, 0))
            else:
                r = pr / a
                g = pg / a
                b = pb / a
                raw.extend((
                    int(max(0, min(255, round(r)))),
                    int(max(0, min(255, round(g)))),
                    int(max(0, min(255, round(b)))),
                    int(max(0, min(255, round(a * 255.0)))),
                ))

    def chunk(tag: bytes, data: bytes) -> bytes:
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


def write_ico(path: str, sizes: list[int]) -> None:
    images = [(s, make_png(s)) for s in sizes]
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = bytearray()
    payload = bytearray()
    for s, png_bytes in images:
        dim = 0 if s >= 256 else s
        entries.extend(
            struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png_bytes), offset)
        )
        payload.extend(png_bytes)
        offset += len(png_bytes)
    with open(path, "wb") as f:
        f.write(header + entries + payload)


def main() -> None:
    out_dir = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))
    os.makedirs(out_dir, exist_ok=True)
    ico_path = os.path.join(out_dir, "axioncut.ico")
    png_512_path = os.path.join(out_dir, "axioncut_512.png")
    png_1024_path = os.path.join(out_dir, "axioncut_1024.png")
    write_ico(ico_path, [16, 32, 48, 64, 256])
    with open(png_512_path, "wb") as f:
        f.write(make_png(512))
    with open(png_1024_path, "wb") as f:
        f.write(make_png(1024))
    print(f"Generated {ico_path}, {png_512_path} & {png_1024_path}")


if __name__ == "__main__":
    main()
