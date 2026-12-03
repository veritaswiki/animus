# Out-of-Repo Personal Profiles

Animus strictly separates the **public open-source repository** from **personal runtime state**.

Never place personal files inside `profiles/personal/` (blocked by `.gitignore` and `scripts/privacy-scan.sh`). Instead, store runtime state in your channel-isolated directory outside this repository:

- **`stable` channel**: `~/.animus/`
- **`dev` channel**: `~/.animus-dev/`

## Expected Out-of-Repo Layout

```text
~/.animus/                       # or ~/.animus-dev/ for dev channel
├── config.toml                  # Copied & customized from config.example.toml
├── gemini/                      # Isolated ACP --gemini-dir
├── run/
│   └── animus-daemon.sock       # 0600 Unix Domain Socket
├── cas/                         # Atomic c1..c8 Harness gene snapshots
├── traces/                      # Out-of-band lossless traces & UI HTML artifacts
├── backups/                     # Pre-upgrade config snapshots for atomic rollback
└── plugins/
    ├── memory/                  # External MemoryProvider adapters
    ├── mcp/                     # Data-plane MCP server manifests
    ├── hooks/                   # Custom HookPlugin adapters
    └── themes/                  # Custom UiTheme bundles
```
