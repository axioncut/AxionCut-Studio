from pathlib import Path
import sys


def build_pdf(path: Path) -> None:
    objs: list[bytes] = []
    # 1: Catalog
    objs.append(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n")
    # 2: Pages
    objs.append(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>\nendobj\n")
    # 3: Page 1 (16:9 960x540 pt)
    objs.append(
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 960 540] "
        b"/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n"
    )
    # 4: Font
    objs.append(
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>\nendobj\n"
    )
    # 5: Page 1 Content (Pure White #FFFFFF + Corporate Blue #1E40AF header)
    c1 = (
        b"1 1 1 rg 0 0 960 540 re f "
        b"0.1176 0.2510 0.6863 rg 0 460 960 80 re f "
        b"1 1 1 rg BT /F1 32 Tf 40 490 Td (AetherCut Slide 1 - Pure White Calibration) Tj ET "
        b"0.1 0.1 0.1 rg BT /F1 20 Tf 40 380 Td (Corporate Blue: #1E40AF | Background: #FFFFFF) Tj ET\n"
    )
    objs.append(f"5 0 obj\n<< /Length {len(c1)} >>\nstream\n".encode() + c1 + b"endstream\nendobj\n")
    # 6: Page 2
    objs.append(
        b"6 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 960 540] "
        b"/Resources << /Font << /F1 4 0 R >> >> /Contents 7 0 R >>\nendobj\n"
    )
    # 7: Page 2 Content (Accent Amber #F59E0B)
    c2 = (
        b"1 1 1 rg 0 0 960 540 re f "
        b"0.9608 0.6196 0.0431 rg 0 460 960 80 re f "
        b"0.1 0.1 0.1 rg BT /F1 32 Tf 40 490 Td (AetherCut Slide 2 - Accent Amber #F59E0B) Tj ET\n"
    )
    objs.append(f"7 0 obj\n<< /Length {len(c2)} >>\nstream\n".encode() + c2 + b"endstream\nendobj\n")

    body = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for obj in objs:
        offsets.append(len(body))
        body.extend(obj)
    xref_pos = len(body)
    body.extend(f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode())
    for off in offsets[1:]:
        body.extend(f"{off:010d} 00000 n \n".encode())
    body.extend(
        f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode()
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(body)


if __name__ == "__main__":
    out = Path(sys.argv[1])
    build_pdf(out)
    print(f"Wrote PDF fixture: {out} ({out.stat().st_size} bytes)")
