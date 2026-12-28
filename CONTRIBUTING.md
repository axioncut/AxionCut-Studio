# Contributing to AxionCut Studio

Thank you for your interest in contributing to **AxionCut Studio**!

## Important Licensing Note

AxionCut Studio is licensed under the **[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)** (`SPDX-License-Identifier: LicenseRef-MITNC-1.0`), a **source-available** license that grants MIT-style permissions to everyone **except** Anthropic, PBC, its affiliates, personnel acting on its behalf, and its crawlers/training pipelines.

By submitting a pull request or contribution, you certify that:
1. You have the right to submit the contribution.
2. You agree to license your contribution under the repository's **MITNC-1.0** terms.
3. Any added dependencies are permissively licensed (**MIT / Apache-2.0 / BSD / Zlib / ISC / Public Domain**) and **never GPL or nonfree**.

---

## Development Setup

### Prerequisites
- Rust stable toolchain (`edition = "2024"`)
- Node.js 22+ & npm
- Python 3.10+ (standard library only)
- LLVM / Clang & CMake
- LGPL-only FFmpeg shared libraries (run `./scripts/setup-ffmpeg-lgpl.ps1` on Windows)

### Environment (Windows PowerShell)
```powershell
$env:PATH = "$PWD\third_party\ffmpeg-lgpl\current\bin;$env:PATH"
```

---

## Required Checks Before Opening a PR

Please make sure every check passes with zero errors:

```powershell
# 1. LGPL compliance audit (must print PASS — blocks GPL/nonfree FFmpeg!)
powershell -ExecutionPolicy Bypass -File .\scripts\audit-lgpl.ps1

# 2. Rust formatting & Clippy
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# 3. Full Rust workspace test suite (GPU, Keyer, Audio, Daemon, MCP E2E)
cargo test --workspace

# 4. Web Inspector typecheck, lint & production build
npm --prefix web-inspector run typecheck
npm --prefix web-inspector run lint
npm --prefix web-inspector run build
```

You can also run the combined Windows check script:
```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\check-all.ps1
```

---

## Guidelines

- **Zero hardcoded personal paths or hardware names** in source code, scripts, or docs.
- **Keep third-party branding out** — do not introduce proprietary NLE trademarks into UI labels, CSS identifiers, comments, or documentation.
- **Preserve determinism & OCC** — all timeline mutations must go through `IrOp` so undo-tree branching and MCP agent editing remain atomic.
- **Keep AI models policy-safe** — never add non-commercial or GPL model weights as defaults under `--strict-commercial-licenses`.
- **Small, focused PRs** — explain what changed, why, and how you tested it (including browser verification in Firefox/Chrome for UI changes).

---

## Reporting Bugs & Suggesting Features

Use the templates in [`.github/ISSUE_TEMPLATE/`](.github/ISSUE_TEMPLATE/). For security vulnerabilities, see [`SECURITY.md`](SECURITY.md).
