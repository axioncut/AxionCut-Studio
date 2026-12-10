"""Generate deterministic AetherCut Studio application icons (.ico for Windows & 512/1024px .png for macOS)."""
import math
import os
import struct
import sys
import zlib


def make_png(size: int) -> bytes:
    """Render anti-aliased AetherCut Studio emblem (dark lens + R/G/B studio dots + coral ring)."""
    w = h = size
    cx = cy = (size - 1) * 0.5
    r_bg = size * 0.46
    r_ring = size * 0.34
    ring_half = max(1.2, size * 0.038)
    dot_r = size * 0.088
    dots = [
        (cx, cy - size * 0.145, (59, 130, 246)),    # Blue top
        (cx - size * 0.13, cy + size * 0.10, (34, 197, 94)),   # Green bottom-left
        (cx + size * 0.13, cy + size * 0.10, (224, 72, 62)),   # Coral red bottom-right
    ]

    raw = bytearray()
    for y in range(h):
        raw.append(0)  # PNG filter type 0 (None)
        for x in range(w):
            dx = x - cx
            dy = y - cy
            dist = math.hypot(dx, dy)

            # Rounded dark studio badge background
            bg_a = max(0.0, min(1.0, r_bg - dist + 0.8))
            if bg_a <= 0.0:
                raw.extend((0, 0, 0, 0))
                continue

            # Subtle vertical studio gradient (#1b2130 -> #0f131b)
            t = y / max(1, h - 1)
            r = 27.0 * (1.0 - t) + 14.0 * t
            g = 33.0 * (1.0 - t) + 18.0 * t
            b = 48.0 * (1.0 - t) + 27.0 * t

            # Outer subtle slate border
            border_cov = max(0.0, min(1.0, (dist - (r_bg - max(1.0, size * 0.025))) / 1.5))
            if border_cov > 0.0:
                r = r * (1.0 - border_cov * 0.6) + 71.0 * (border_cov * 0.6)
                g = g * (1.0 - border_cov * 0.6) + 85.0 * (border_cov * 0.6)
                b = b * (1.0 - border_cov * 0.6) + 105.0 * (border_cov * 0.6)

            # Coral outer studio ring (#e0483e)
            ring_d = abs(dist - r_ring)
            ring_cov = max(0.0, min(1.0, ring_half - ring_d + 0.7))
            if ring_cov > 0.0:
                r = r * (1.0 - ring_cov) + 224.0 * ring_cov
                g = g * (1.0 - ring_cov) + 72.0 * ring_cov
                b = b * (1.0 - ring_cov) + 62.0 * ring_cov

            # 3 RGB color-wheel dots
            for dcx, dcy, (dr, dg, db) in dots:
                dd = math.hypot(x - dcx, y - dcy)
                cov = max(0.0, min(1.0, dot_r - dd + 0.7))
                if cov > 0.0:
                    r = r * (1.0 - cov) + dr * cov
                    g = g * (1.0 - cov) + dg * cov
                    b = b * (1.0 - cov) + db * cov

            raw.extend((
                int(max(0, min(255, round(r)))),
                int(max(0, min(255, round(g)))),
                int(max(0, min(255, round(b)))),
                int(max(0, min(255, round(bg_a * 255.0)))),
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
    ico_path = os.path.join(out_dir, "aethercut.ico")
    png_512_path = os.path.join(out_dir, "aethercut_512.png")
    png_1024_path = os.path.join(out_dir, "aethercut_1024.png")
    write_ico(ico_path, [16, 32, 48, 64, 256])
    with open(png_512_path, "wb") as f:
        f.write(make_png(512))
    with open(png_1024_path, "wb") as f:
        f.write(make_png(1024))
    print(f"Generated {ico_path}, {png_512_path} & {png_1024_path}")


if __name__ == "__main__":
    main()
