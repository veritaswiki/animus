# Animus Linux Isolated Auto-Update & Rollback

Physically isolates the running `animus-daemon` installation (`~/.local/share/animus/releases/<ver>` + `current` symlink) from any local development checkout, verifies GitHub Release `SHA256SUMS` fail-closed, probes `/healthz`, and rolls back atomically on failure.

## Enable Manually

```bash
install -m 0755 deploy/animus-update.sh ~/.local/bin/animus-update.sh
install -m 0644 deploy/animus-update.service.template ~/.config/systemd/user/animus-update.service
install -m 0644 deploy/animus-update.timer.template ~/.config/systemd/user/animus-update.timer
systemctl --user daemon-reload
systemctl --user enable --now animus-update.timer
```

## Verify (Dry-Run & Timer Status)

```bash
~/.local/bin/animus-update.sh --dry-run
systemctl --user list-timers animus-update.timer
```

## Manual Rollback

```bash
~/.local/bin/animus-update.sh --rollback
```

## Offline Sandbox Self-Test

```bash
bash deploy/test-animus-update.sh
```
