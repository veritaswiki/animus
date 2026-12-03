# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Monorepo bootstrap with Rust workspace (`animus-protocol`, `animus-core`, `animus-acp`, `animus-daemon`, `animus-hook`, `animus-cli`), Go `desktop/` skeleton, and `web/docs` + `web/app` skeletons.
- Shared `animus-protocol` contract crate covering dual-channel isolation (`dev`/`stable`), out-of-repo profile & plugin configs, tiered Generative UI schemas (`CardSchema`, `Tier2Widget`, `UiArtifactRef`), Google A2A protocol & relay frames, and Harness²/FreeHand/DAG primitives.
- Three-tier anti-leakage security gates (`.gitignore`, `.githooks/pre-commit`, `scripts/privacy-scan.sh`, and CI privacy gate).
- Dual-channel lifecycle scripts (`scripts/dev-ctyun.sh` and `scripts/install-stable-macos.sh` with atomic rollback).
- GitHub Actions CI, gated SemVer Release, and Web deployment workflows.
