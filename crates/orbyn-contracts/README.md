# orbyn-contracts

The wire contract: serialized types shared by the service and the UI, with no
behaviour. Timestamps are RFC 3339 UTC strings and ids are opaque strings.

## Contract

Every public type, across 58 domains under `src/` (`account`, `acp`, `assets`,
`attachments`, `automations`, `autopilot`, `background`, `blocks`, `checkpoints`,
`classes`, `code_mode`, `crew/`, `crew_backtest`, `crew_cancel`, `crew_capacity`,
`crew_dashboard`, `crew_escapes`, `crew_head_proof`, `crew_lead`, `crew_lessons`,
`crew_oracle`, `crew_rerun`, `crew_review_controls`, `crew_skill_proposals`, `crew_tiers`,
`crew_timeline`, `devices`, `engine_host`, `engines`, `explorer`, `files`, `gate_history`,
`git`, `governance`, `guard`, `history`, `installs`, `issues`, `library`, `memory`,
`operations`, `preview`, `profiles`, `projects`, `pulls`, `redaction`, `repos`, `runs`,
`settings`, `shell`, `terminal`, `text_generators`, `threads`, `tools`, `transcripts`,
`updates`, `usage`, `workspace`), with the Crew Protocol v0 objects in `src/crew/`, which
[docs/crew/protocol](../../docs/crew/protocol/README.md) specifies and its test checks. `lib.rs` only re-exports them, so paths stay `orbyn_contracts::Type`.
`npm run generate` in `web` (which runs
`cargo test -p orbyn-contracts`) writes their TypeScript into `web/src/generated`.

## Consumers

- `orbyn-core` and `orbynd`, as Rust types.
- `web`, only through `web/src/generated`.

## Known limitations

- `web/src/generated` is committed, not built. Commit it in the same commit as
  every contract change, or the UI and service disagree.
- A type's domain file is the only place to edit it; the `wire!` and `wire_enum!`
  macros live in `src/macros.rs`.
