# chepi — deployment on the devbox

One binary (`chepi-daemon`) served on the devbox behind `tailscale serve`: the
SPA is static files served by the same process, the API is REST + SSE on
`127.0.0.1:8787`, and state lives under `~/.local/state/chepi`.

The diagram marks what exists today (`status: existing`) and what design.md §4
still calls for (`status: planned`).

```mermaid
flowchart LR
  subgraph clients["Clients"]
    Browser["Browser / phone<br/>tailnet member"]
  end

  TS["tailscale serve<br/>https://devbox.tail843...ts.net"]

  subgraph devbox["devbox (this machine)"]
    Unit["systemd --user unit<br/>chepi-daemon.service"]
    Token["CHEPI_TOKEN<br/>environment file 0600"]
    Daemon["chepi-daemon<br/>127.0.0.1:8787 · axum"]
    Dist["CHEPI_UI_DIST<br/>crates/chepi-daemon/ui/dist"]
    State["~/.local/state/chepi<br/>SQLite WAL (chepi.db, schema v5)"]
    Keys["keys/&lt;service&gt;/&lt;account&gt;<br/>FileKeySource 0600<br/>(keyring first; devbox has no secret service)"]
    Proc["setsid nohup process<br/>token in /tmp/chepi-daemon-token"]
  end

  subgraph external["External"]
    Providers["Model providers<br/>OpenRouter · OpenAI-compatible · Anthropic"]
  end

  Browser -->|"HTTPS + Bearer token"| TS
  TS -->|"reverse proxy"| Daemon
  Daemon -->|"serves SPA + /api/*"| Dist
  Daemon -->|"rusqlite WAL"| State
  Daemon -->|"KeySource"| Keys
  Daemon -->|"outbound HTTPS"| Providers
  Unit -.->|"planned: starts and restarts"| Daemon
  Unit -.->|"planned: EnvironmentFile"| Token
  Proc -.->|"today: manual launch"| Daemon
```

## Today vs target

| Concern | Today | Target (design.md §4) |
| --- | --- | --- |
| Process | `setsid nohup ./target/release/chepi-daemon` | `systemd --user` unit, `Restart=on-failure` |
| Token | `/tmp/chepi-daemon-token` (ephemeral) | `EnvironmentFile` under `~/.config/chepi` (0600) |
| SPA | `CHEPI_UI_DIST` points at the git checkout | `dist/` bundled with the install |
| State | `~/.local/state/chepi/chepi.db` (WAL) | Same, plus backups |
| Keys | file 0600 in `~/.local/state/chepi/keys/` (no secret service on the devbox) | Same; keyring when a session bus exists |
| Exposure | `tailscale serve` → `127.0.0.1:8787` | Same |
| Single instance | none (a second daemon would share the DB) | lock file / port guard |

## Gaps

- No systemd unit yet: a reboot leaves the daemon down and the token lost.
- No backup rotation for `chepi.db`.
- No single-instance guard: two daemons on the same state dir would race on
  `works` (both sweep stale `Running` works at boot).
