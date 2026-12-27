# Plan 0002 — VitePress Documentation, GitHub Pages & Package Publishing

- **ID**: `0002`
- **Status**: `done`
- **Progress**: `4/4 steps`
- **Last updated**: `2026-12-26`
- **Related ADRs**: `ADR-001` through `ADR-010`
- **Open questions**: None

## Objective

Create clear English VitePress documentation focused on integrating `react-native-extended` into React Native apps (deployed via GitHub Actions to GitHub Pages), refresh the root `README.md`, and prepare npm (`react-native-extended`, `@react-native-extended/cli`) and crates.io (`rnx-core`, `rnx-ffi`, `rnx-wasm`) packages for public release with automated verification and release workflows.

---

## Steps (`4/4`)

- [x] `P1`: Configure npm build outputs (`dist/`, `.d.ts`, bundled `wasm/`), package metadata, `Cargo.toml` publish metadata, `scripts/check-publish.mjs`, and `.github/workflows/release.yml`.
  - **Verification criteria**: `pnpm build` and `pnpm pack:check` produce clean tarballs (no `cpp/tests/`, no `workspace:` links) and validate Rust crate packaging.
- [x] `P2`: Install and configure VitePress (`docs/.vitepress/config.mts`) with GitHub Pages deployment workflow (`.github/workflows/docs.yml`).
  - **Verification criteria**: `oxfmt` and `oxlint` pass with 0 warnings/errors.
- [x] `P3`: Author React Native-focused English documentation across `docs/index.md`, `docs/guide/*`, and `docs/reference/*`.
  - **Verification criteria**: `pnpm docs:build` succeeds with zero dead links and generates `docs/.vitepress/dist/index.html`.
- [x] `P4`: Update root `README.md` with shipped API examples, VitePress links, CLI guide, and publishing instructions.
  - **Verification criteria**: All relative links in `README.md` resolve on disk.
