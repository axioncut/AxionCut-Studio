# Security Policy

## Supported Versions

| Version | Supported |
|---|---|
| `0.1.x` | ✅ Yes |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately via **GitHub Security Advisories** ("Report a vulnerability" on the repository's **Security** tab), including:
- Affected version and operating system
- Minimal reproduction steps or proof of concept
- Potential impact (e.g., loopback escape, command injection, secret leak, path traversal)

You can expect an initial acknowledgment within **72 hours** and regular updates until a fix is released.

---

## Security Architecture Highlights

AxionCut Studio is designed around strict local-first isolation:

1. **Loopback-Only Web Server** — The local studio daemon binds to `127.0.0.1` and enforces **CSWSH Origin validation** plus token protection on API and WebSocket endpoints.
2. **Secret Masking & Local Storage** — Optional BYOK provider API keys are masked in API responses and stored only in the gitignored `axioncut.admin.json` inside your OS user data directory.
3. **Offline Privacy Mode** — Enabling "Local AI Only" in the Admin Center blocks all outbound AI provider network requests.
4. **Hardened Web-Graphics Sandbox** — `axioncut-gfx-web` enforces a strict `NetworkGuard` so offline HTML/SVG/Canvas rendering cannot make external network calls.
5. **Verified Model Downloads** — The 1-click Model Downloader enforces SHA-256 checksum verification, blocks foreign/userinfo loopback URLs, and applies `--strict-commercial-licenses` by default.
6. **Desktop Guard** — The built-in Studio File Explorer protects sensitive directory operations and prevents accidental destructive writes.
