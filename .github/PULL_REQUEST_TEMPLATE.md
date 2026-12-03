## Summary

<!-- Describe what this change does and why. Link related issues (e.g. Fixes #123). -->

## Scope

- [ ] Core (`crates/usbuddy-core`)
- [ ] Installer (`cli` / `tui` / `gui`)
- [ ] Runtime (`crates/usbuddy-runtime`)
- [ ] Embedded chat UI (`ui/web` + rebuilt `ui/web/dist`)
- [ ] Home Assistant add-on / integration (`usbuddy-addon`, `integrations/homeassistant`)
- [ ] Documentation / GitHub Pages site (`docs`, `site`, root docs)

## Validation checklist

Check everything relevant to this PR (see [CONTRIBUTING.md](../CONTRIBUTING.md)):

- [ ] `cargo fmt --all` and `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `npm --prefix ui/web run lint && npm --prefix ui/web run test && npm --prefix ui/web run build` (if `ui/web` changed, with `ui/web/dist/` committed)
- [ ] `npm --prefix site run build` (if docs, catalog, voice packs, or `site/` changed)
- [ ] `cargo run -p xtask -- version-check` (workspace version bumped in `Cargo.toml` if runtime behavior or drive layout changed)
- [ ] Preserves USBuddy invariants (atomic drive writes, RAM-only runtime, anti-swap RAM gate, SHA256 verification, no phone-home)

## Screenshots or logs

<!-- Include screenshots for GUI/web/site updates or relevant command logs when applicable. -->
