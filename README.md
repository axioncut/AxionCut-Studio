# AetherCut

**100% KI-Agent-Native SOTA Videoeditor- & Compositing-Plattform + Human-in-the-Loop Web-Inspector**

- **Architektur & Spezifikation (v2.1):** `docs/AetherCut_Spezifikation.md`
- **Must-Have-Phasenplan (Phasen 1–4):** `docs/AetherCut_MustHave_Phasenplan.md`
- **Operativer Implementierungsplan (M0–M14):** `docs/AetherCut_Implementierungsplan.md`

## Schnellstart (Windows 11)

1. LGPL-FFmpeg Dev-Bundle laden & konfigurieren:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/setup-ffmpeg-lgpl.ps1
   ```
2. LGPL-Lizenz-Audit prüfen:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/audit-lgpl.ps1
   ```
3. Synthetische Test-Fixtures erzeugen:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/gen-test-fixtures.ps1
   ```
4. Workspace prüfen & testen:
   ```powershell
   cargo test --workspace
   ```
