# AGENTS.md

Notes for coding agents (and humans) working on Tesseract: cross-rollup atomic swap coordination for Ethereum L2s. Vyper contracts in `contracts/`, a Python test suite on py-evm in `tests/`, and a Rust relayer scaffold in `relayer/`.

## Commands

These match `.github/workflows/pr-checks.yml`.

```sh
# Python / contracts (Python 3.11, uv)
uv sync --all-extras --python 3.11
uv run black --check .                  # format check
uv run ruff check .                     # lint
uv run pytest tests/test_compilation.py -v   # all contracts compile
uv run pytest tests/ -v                 # full suite (~2 min); tests/integration/ skips without anvil

# Anvil integration tests (not in CI yet; needs Foundry's anvil on PATH)
uv run pytest tests/integration/ -v

# Rust relayer
cd relayer
cargo fmt --check
cargo clippy -- -D warnings
cargo test --all-features
```

The compiler is pinned to Vyper 0.3.10 (`vyper>=0.3.10,<0.4.0` in `pyproject.toml`). Do not write Vyper 0.4 syntax until the upgrade issue lands.

## Layout

- `contracts/TesseractBuffer.vy`: core buffer. Commit-reveal, `MIN_RESOLUTION_DELAY`, swap groups, refunds state, pause and circuit breaker.
- `contracts/AtomicSwapCoordinator.vy`: order book (create, fill, cancel, partial fills).
- `contracts/TesseractToken.vy`, `TesseractStaking.vy`, `FeeCollector.vy`, `RelayerRegistry.vy`, `TesseractGovernor.vy`: token and governance contracts.
- `contracts/TesseractSimple.vy`, `TesseractBufferFixed.vy`, `main.vy`, `artifacts/`: older prototypes, kept until a cleanup issue decides their fate.
- `tests/conftest.py`: fixtures, `TransactionState` values and `MIN_RESOLUTION_DELAY`. Each test deploys a fresh contract on an in-memory py-evm chain.
- `tests/integration/`: two-chain tests against local Anvil nodes.
- `relayer/src/`: `chain/` (providers, listener, finality), `coordination/` (engine, dependency graph), `tx/` (sender, nonce, gas), `state/` (PostgreSQL), `events/`, `metrics/`, `api/`.
- `scripts/`: deployment and operations scripts (testnets). `config/networks.json`: network settings.
- `infrastructure/terraform/`, `relayer/monitoring/`: AWS and Prometheus/Grafana configuration.
- `docs/`: Markdown docs. `documentation/`: the mkdocs site for docs.cryptuon.com/tesseract. `website/`: Astro site source.

## Conventions

- Vyper 0.3.x enums are bit flags: the first member is 1, then 2, 4, 8, ... An unset storage slot reads as 0, so test existence with `== empty(TransactionState)`, never `== TransactionState.EMPTY`. In tests use the values in `tests/conftest.py`.
- `resolve_dependency` needs `MIN_RESOLUTION_DELAY` (2) blocks after buffering. In tests call `w3.testing.mine(MIN_RESOLUTION_DELAY)` first.
- Reverts surface as `eth_tester.exceptions.TransactionFailed` in unit tests and `web3.exceptions.ContractLogicError` against Anvil. Catch those, not bare `Exception`.
- Python is formatted with black and linted with ruff (config in `pyproject.toml`). Rust uses rustfmt and clippy with `-D warnings`.
- Keep GitHub Actions pinned by commit SHA, as in the existing workflows.
- Add tests for behaviour changes. Unit tests must not need network access or real keys.

## Do not touch

- Performance, gas and latency figures in `README.md` and `ROADMAP.md`. Do not add numbers without a reproducible benchmark in the repo.
- `.github/workflows/deploy-mainnet.yml` and `deploy-testnet.yml` unless the issue is about them. Never run a deployment, and never use a funded key or a mainnet RPC.
- `uv.lock` and `relayer/Cargo.lock` beyond what your change needs.
- `docs/a16z-startup-school/` (historical pitch material).

## Picking work

- Look for issues labelled [`agent-ready`](https://github.com/cryptuon/tesseract/issues?q=is%3Aissue+is%3Aopen+label%3Aagent-ready): they name the files involved and list "Done when" criteria.
- All open work is on the roadmap board: https://github.com/orgs/cryptuon/projects/1
- Comment on the issue to claim it, keep the PR to one issue, and link it with `Fixes #N`.
- See `CONTRIBUTING.md` for the PR flow and `SECURITY.md` for reporting vulnerabilities (public issues with the `security` label by default; private reporting when a finding must stay private).
