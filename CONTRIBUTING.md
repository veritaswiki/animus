# Contributing to Animus

Thank you for contributing to Animus! This repository is **100% generic open-source software** designed with strict separation between public code and personal runtimes.

## Development Workflow (`Git + PR`)

1. Never push feature work directly to `main`. Branch from `main` using `feat/<topic>`, `fix/<topic>`, or `docs/<topic>`.
2. Enable repository hooks immediately after cloning:
   ```bash
   git config --local core.hooksPath .githooks
   ```
3. Configure a valid commit author identity locally (never use `*@local` placeholder emails):
   ```bash
   git config --local user.name "<your-github-handle>"
   git config --local user.email "<id>+<your-github-handle>@users.noreply.github.com"
   ```
4. Test all changes inside the isolated `dev` channel (`ANIMUS_CHANNEL=dev`, `~/.animus-dev/`, port `17421`) so `stable` installations (`~/.animus/`, port `17420`, `/Applications/Animus.app`) are never affected.

## Mandatory Pre-PR Checks

Every pull request must pass all three quality & privacy gates:

```bash
./scripts/privacy-scan.sh --all
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

If touching `desktop/` or `web/`:

```bash
(cd desktop && go vet ./... && go test ./... && GOOS=darwin GOARCH=arm64 CGO_ENABLED=0 go build ./...)
(cd web/docs && npm run check)
(cd web/app && npm run check)
```

## Public Repository Privacy Red Lines

Never commit any of the following into tracked files:
- API keys, OAuth tokens, cookies, private keys, or live secrets (use `@secret:<name>` placeholders and `.env.example` / `config.example.toml`).
- Private Tailscale CGNAT IPv4 addresses (`100.64.0.0/10`) or private hostnames.
- Hardcoded machine-specific home paths (always use `~/` or `$HOME/`).
- Personal emails, private prompts, personal memory endpoints, or live runtime artifacts (`.animus*`, `profiles/personal/`, `transcript*.jsonl`).

## One-Way Release Promotion

Releases follow a strict one-way path:

1. Develop and validate on `feat/*` / `fix/*` in the `dev` channel.
2. Merge via PR into `main` after CI and privacy gates are green.
3. From a clean `main` checkout, update `CHANGELOG.md` and create an annotated SemVer tag (`git tag -a vX.Y.Z -m "Release vX.Y.Z"`).
4. GitHub Actions verifies the tag is an ancestor of `origin/main`, builds cross-platform binaries and `Animus.app`, generates `SHA256SUMS`, and publishes the GitHub Release.
5. `stable` installations upgrade explicitly from verified Release artifacts with atomic rollback support.
