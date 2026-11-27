# 1claw-agent-leash

A safety harness for AI agents. Give each agent its own scoped [1Claw](https://1claw.co) key, write its access rules visually, watch every secret it touches live, and pull the plug with one click.

![Access matrix](docs/screenshots/access.png)

AI agents need API keys, but handing a coding assistant or a support bot your real `.env` is how keys leak. 1Claw already gives every agent its own identity, key and policies. Agent Leash puts all of that in one desktop app.

## What it does

- **One key per agent.** Create an agent and it gets its own `ocv_` key. The key is shown exactly once: the dialog won't close until you confirm you've saved it, and it clears the clipboard afterwards.
- **Access matrix.** Every secret in every vault the agent can reach, with ✔ or — for read, write and delete. It's worked out from the agent's real policies: highest priority wins, deny beats allow, and no matching rule means no access. Hover a cell to see which rule decided it.
- **Test a path.** Type `production/stripe/secret_key` and see instantly whether the agent could read, write or delete it.
- **Rules.** Add or remove the agent's 1Claw policies: a path pattern (`openai/*`, `db/**`), permissions, allow or deny, a priority, and optional expiry (1 hour, 24 h or 7 days, for temporary access). While you type, it shows how many secrets the pattern matches.
- **Live activity.** Polls the 1Claw audit log for that agent and highlights each new event as it arrives, so you can see a `secret.read_denied` the moment it happens.
- **Kill switch.** Disables the agent, then rotates its key and throws the new one away. Anything still holding the old key is locked out immediately. You can also rotate a key normally, or re-enable a disabled agent.
- Material You look, with light or dark themes and seven seed colors.

| | |
|---|---|
| ![Live activity](docs/screenshots/live.png) | ![Rules](docs/screenshots/rules.png) |
| Live audit feed for one agent | Rules, with the inline editor |
| ![New agent](docs/screenshots/new.png) | ![Key shown once](docs/screenshots/key.png) |
| New agent: vaults, a starting rule, expiry | The one-time key |
| ![Kill switch](docs/screenshots/kill.png) | ![Light](docs/screenshots/light.png) |
| Kill switch | Light theme |

*(screenshots use a fake local 1Claw server, so no real keys appear)*

## 1Claw endpoints it uses

| What | Endpoint |
|---|---|
| list / create / update / delete agents | `GET/POST /v1/agents`, `PATCH/DELETE /v1/agents/{id}` |
| bind vaults, enable / disable | `PATCH /v1/agents/{id}` with `vault_ids`, `is_active` |
| rotate key | `POST /v1/agents/{id}/rotate-key` |
| rules | `GET/POST /v1/vaults/{id}/policies`, `DELETE …/policies/{pid}` |
| what exists to protect | `GET /v1/vaults/{id}/secrets` (metadata only, no values) |
| live feed | `GET /v1/audit/events?actor_id={agent}` |

Agents then sign in themselves with `POST /v1/auth/agent-token` using their `ocv_` key.

## Running it

```sh
cargo run --release
```

Connect with a personal key (`1ck_...`) that can manage agents. Tick *Remember me* to stay signed in. The key is then saved to `~/.config/agent-leash/settings.json` with `0600` permissions, and it's never saved if you leave the box unticked. You can also pass it in with `ONECLAW_API_KEY=1ck_... cargo run --release`.

Linux needs the usual egui libraries: `libxkbcommon-dev libgl1-mesa-dev libwayland-dev`.

## Layout

```
src/
  policy.rs   glob matching + "can this agent do X" evaluation (unit tested)
  app.rs      state, 1Claw calls on worker threads, kill switch, account
  ui.rs       agents drawer, access matrix, rules, live feed, dialogs
  api.rs      1Claw REST client (shared with the other 1claw-* apps)
  theme.rs    Material You palette + widgets (shared)
```

The access matrix is a preview computed in the app. The 1Claw server always makes the final decision.

MIT licensed.
