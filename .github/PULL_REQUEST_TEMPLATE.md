## Summary
Briefly describe what this pull request changes and why.

## Related Issue
Closes #

## Type of Change
- [ ] Bug fix
- [ ] New feature
- [ ] Refactor / Performance
- [ ] Documentation / Packaging
- [ ] Security fix

## Verification Checklist
- [ ] `scripts/audit-lgpl.ps1` passes (no GPL / nonfree FFmpeg libraries introduced)
- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace` passes
- [ ] `npm --prefix web-inspector run typecheck && npm --prefix web-inspector run lint && npm --prefix web-inspector run build` passes (if UI changed)
- [ ] No hardcoded personal paths, secrets, or third-party NLE trademarks added
- [ ] Contribution is submitted under the **MITNC-1.0** license (`LICENSE`)
