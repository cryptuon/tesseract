# CLAUDE.md

Read [AGENTS.md](AGENTS.md) first. It has the exact commands CI runs, the repository layout, conventions and the "do not touch" list. This file only adds notes specific to Claude Code.

- The project is alpha. The Rust relayer is a scaffold (placeholder event topics and call selector), and cross-rollup atomicity relies on the relayer holding `RESOLVE_ROLE`. Do not describe it as production-ready, audited or trustless.
- Vyper 0.3.10 syntax: byte arrays are `Bytes[n]`, the ERC-20 interface is `from vyper.interfaces import ERC20`, constructors are `@external def __init__()`. Enum members start at 1 (see AGENTS.md).
- The full test suite deploys a fresh contract per test on py-evm and takes about two minutes. Run a single file with `uv run pytest tests/<file>.py -v` while iterating.
- Never deploy, and never put private keys, RPC URLs with API keys, or `.env` files in commits.
