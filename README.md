<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/banner-dark.svg">
    <img src=".github/assets/banner-light.svg" alt="Tesseract: cross-rollup atomic swap coordination for Ethereum L2s" width="100%">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/cryptuon/tesseract/actions/workflows/pr-checks.yml"><img src="https://github.com/cryptuon/tesseract/actions/workflows/pr-checks.yml/badge.svg" alt="PR Checks"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/status-alpha-orange" alt="Status: alpha">
  <img src="https://img.shields.io/badge/token-none-lightgrey" alt="Token: none">
  <a href="https://github.com/cryptuon/tesseract/issues?q=is%3Aopen+label%3A%22good+first+issue%22"><img src="https://img.shields.io/github/issues/cryptuon/tesseract/good%20first%20issue?label=good%20first%20issues" alt="Good first issues"></a>
  <a href="https://github.com/cryptuon/tesseract/discussions"><img src="https://img.shields.io/github/discussions/cryptuon/tesseract" alt="Discussions"></a>
  <img src="https://img.shields.io/badge/Vyper-0.3.10-blue" alt="Vyper 0.3.10">
</p>

<p align="center">
  <a href="https://docs.cryptuon.com/tesseract/">Docs</a> ·
  <a href="https://tesseract.cryptuon.com/">Website</a> ·
  <a href="https://github.com/orgs/cryptuon/projects/1">Roadmap board</a> ·
  <a href="https://github.com/cryptuon/tesseract/discussions">Discussions</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="https://github.com/cryptuon/talent">Talent hub</a>
</p>

## What and why

**Tesseract is a cross-rollup atomic swap coordination protocol for Ethereum L2s.** Each rollup runs a `TesseractBuffer` contract that records swap legs, hides payloads with commit-reveal, enforces a minimum block delay before resolution, and groups legs into deadline-bounded swap groups. A Rust relayer watches the buffers and resolves legs once every leg in a group is ready.

It is for agents, intent solvers and DeFi protocols that act across several L2s in one logical action: if one leg lands and another does not, the actor is left holding a half-finished position. Tesseract's goal is an all-or-nothing outcome for a group of legs on different rollups. The design follows the paper *Towards Universal Atomic Composability: A Formal Model for Multi-Rollup Environments on Ethereum* ([arXiv:2311.00422](https://arxiv.org/abs/2311.00422)).

<p align="center"><img src=".github/assets/terminal.svg" alt="Terminal session: Vyper 0.3.10 version check, then the resolution-delay, commit-reveal and swap-group tests passing on py-evm" width="860"></p>

## Status

> **Alpha, not audited, not deployed.** The Vyper contracts compile and have a py-evm test suite. The Rust relayer decodes the buffer's real events and encodes resolve/execute/expire calls, but it has never run end to end against live chains. Cross-rollup atomicity currently depends on the relayer that holds `RESOLVE_ROLE`; there is no on-chain cross-rollup proof. Do not use with real funds.
>
> **Token:** none exists. The draft token code in this repo is not deployed and has no value. Whether Tesseract ever has a token is for the community to decide by consensus; any token would be earned, never sold.

| | |
|---|---|
| **Works** | Vyper contracts compile (Vyper 0.3.10); `TesseractBuffer` commit-reveal, 2-block resolution delay, swap groups and group expiry, unit-tested on py-evm in CI. Relayer builds, decodes buffer events ([#46](https://github.com/cryptuon/tesseract/pull/46)) and dispatches calls to the origin chain ([#53](https://github.com/cryptuon/tesseract/pull/53)); listener starts at the deployment block, reads `safe`/`finalized` heads, skips removed logs and resumes from checkpoints ([#100](https://github.com/cryptuon/tesseract/pull/100)); wallet config (encrypted keystore or a named key env var) is honoured ([#101](https://github.com/cryptuon/tesseract/pull/101)); all with unit tests. |
| **In progress** | Failure/refund paths for single transactions ([#5](https://github.com/cryptuon/tesseract/issues/5)); two-chain Anvil integration test in CI ([#37](https://github.com/cryptuon/tesseract/issues/37)); Vyper 0.4 port ([#21](https://github.com/cryptuon/tesseract/issues/21)). |
| **Planned** | ERC-7888 storage-proof readiness instead of trusting `RESOLVE_ROLE` ([#57](https://github.com/cryptuon/tesseract/issues/57)); ERC-7683 / Open Intents Framework settlement ([#41](https://github.com/cryptuon/tesseract/issues/41), [#58](https://github.com/cryptuon/tesseract/issues/58)); first testnet pair; audit. |
| **None yet** | Testnet deployment, security audit, gas/latency benchmarks ([#11](https://github.com/cryptuon/tesseract/issues/11)). |

## How it works

A swap group has one leg on each rollup, sharing a `swap_group_id`. Swap groups are tracked per contract, so linking legs on *different* rollups is the relayer's job today. All three calls the relayer makes (`resolve_dependency`, `mark_transaction_executed`, `expire_swap_group`) require `RESOLVE_ROLE`, which is why the relayer operator is the trusted party.

```mermaid
sequenceDiagram
    autonumber
    actor U as User or agent
    participant A as TesseractBuffer (rollup A)
    participant B as TesseractBuffer (rollup B)
    participant L as relayer chain/listener.rs
    participant E as relayer coordination/engine.rs + dependency.rs
    participant S as relayer tx/sender.rs (holds RESOLVE_ROLE)
    participant P as ERC-7888 storage proof (planned)

    Note over U,B: 1. Buffer
    U->>A: buffer_transaction_with_commitment(leg 1, swap_group_id, deadline)
    U->>B: buffer_transaction_with_commitment(leg 2, swap_group_id, deadline)
    U->>A: reveal_transaction(leg 1, payload, secret)
    U->>B: reveal_transaction(leg 2, payload, secret)
    A-->>L: TransactionBuffered / TransactionRevealed
    B-->>L: TransactionBuffered / TransactionRevealed
    L->>E: decoded events (events/mod.rs)

    Note over E,S: 2. Resolve (after MIN_RESOLUTION_DELAY = 2 blocks)
    E->>S: legs resolvable on each origin chain
    S->>A: resolve_dependency(leg 1)
    S->>B: resolve_dependency(leg 2)
    A-->>L: TransactionReady
    B-->>L: TransactionReady

    Note over E,S: 3. Execute when every leg in the group is READY
    E->>S: group ready (trusted off-chain check today)
    S->>A: mark_transaction_executed(leg 1)
    S->>B: mark_transaction_executed(leg 2)

    alt any leg passes its deadline
        S->>A: expire_swap_group(swap_group_id)
        S->>B: expire_swap_group(swap_group_id)
    end

    P--)A: (planned) prove leg 2 READY on rollup B without trusting RESOLVE_ROLE
```

The relayer also has `chain/provider.rs` (WebSocket + HTTP failover), `chain/finality.rs`, `tx/nonce.rs`, `tx/gas.rs`, `state/` (PostgreSQL), `metrics/` (Prometheus) and `api/`. The buffer stores payloads but does not execute them, and holds no funds: refunds are state changes (`REFUNDED`).

## Features

| Feature | Status | Where |
|---|---|---|
| Commit-reveal buffering (`keccak(payload ‖ secret)`) | ✅ works (commitment not yet bound to tx id or chain, [#9](https://github.com/cryptuon/tesseract/issues/9)) | [`contracts/TesseractBuffer.vy`](contracts/TesseractBuffer.vy) |
| 2-block minimum resolution delay | ✅ works | [`contracts/TesseractBuffer.vy`](contracts/TesseractBuffer.vy) |
| Swap groups (up to 4 legs per buffer), group-wide expiry | ✅ works | [`contracts/TesseractBuffer.vy`](contracts/TesseractBuffer.vy) |
| Dependencies (a leg waits for another to be READY) | ✅ works | [`contracts/TesseractBuffer.vy`](contracts/TesseractBuffer.vy) |
| Pause, circuit breaker, role-based access | ✅ works | [`contracts/TesseractBuffer.vy`](contracts/TesseractBuffer.vy) |
| Order book with partial fills and slippage bounds | 🚧 in progress (completion restricted to operators, one reward per order, refunds only to participants: [#85](https://github.com/cryptuon/tesseract/pull/85); staker discount and fee preview still open: [#34](https://github.com/cryptuon/tesseract/issues/34)) | [`contracts/AtomicSwapCoordinator.vy`](contracts/AtomicSwapCoordinator.vy) |
| Refunds for single (ungrouped) transactions | 🚧 in progress ([#5](https://github.com/cryptuon/tesseract/issues/5)) | [`contracts/TesseractBuffer.vy`](contracts/TesseractBuffer.vy) |
| Rust relayer: event decoding, resolve/execute/expire dispatch | 🚧 in progress (not validated on live chains) | [`relayer/`](relayer/) |
| Two-chain integration tests on Anvil | 🚧 in progress (not in CI, [#37](https://github.com/cryptuon/tesseract/issues/37)) | [`tests/integration/`](tests/integration/) |
| Cross-rollup readiness proofs (ERC-7888) | 📋 planned ([#57](https://github.com/cryptuon/tesseract/issues/57)) | |
| ERC-7683 order / OIF solver adapter | 📋 planned ([#41](https://github.com/cryptuon/tesseract/issues/41), [#58](https://github.com/cryptuon/tesseract/issues/58)) | |

## Quick start

Prerequisites: Python 3.11, [uv](https://docs.astral.sh/uv/); Rust stable for the relayer (optional); Foundry's `anvil` for integration tests (optional). These commands match [`.github/workflows/pr-checks.yml`](.github/workflows/pr-checks.yml) and [AGENTS.md](AGENTS.md).

```bash
git clone https://github.com/cryptuon/tesseract.git
cd tesseract
uv sync --all-extras --python 3.11

uv run pytest tests/test_compilation.py -v   # all contracts compile
uv run pytest tests/ -v                      # full suite (~2 min); tests/integration/ skips without anvil
uv run black --check . && uv run ruff check .

# Rust relayer
cd relayer
cargo fmt --check
cargo clippy -- -D warnings
cargo test --all-features
```

The compiler is pinned to Vyper 0.3.10 (`vyper>=0.3.10,<0.4.0`).

## Project layout

```
contracts/        Vyper contracts: TesseractBuffer, AtomicSwapCoordinator, draft token/governance code, old prototypes
tests/            py-evm unit tests; tests/integration/ runs two-chain scenarios on Anvil
relayer/          Rust relayer: src/{chain,coordination,events,tx,state,metrics,api}, migrations, monitoring config
scripts/          testnet deployment, verification and operations scripts
config/           networks.json (testnet and mainnet network settings)
infrastructure/   Terraform for AWS (written, never used for a live deployment)
docs/             Markdown docs and the historical pitch deck
documentation/    MkDocs source for docs.cryptuon.com/tesseract
website/          Astro source for tesseract.cryptuon.com
```

## Contributing

Tesseract needs Vyper, Rust and protocol-research help, and most open issues say exactly which files to touch.

- Start with a [good first issue](https://github.com/cryptuon/tesseract/issues?q=is%3Aopen+label%3A%22good+first+issue%22), or an [`agent-ready`](https://github.com/cryptuon/tesseract/issues?q=is%3Aopen+label%3Aagent-ready) issue with "Done when" criteria.
- See all open work on the [roadmap board](https://github.com/orgs/cryptuon/projects/1), and longer-term direction in [ROADMAP.md](ROADMAP.md).
- Join the design conversations in [Discussions](https://github.com/cryptuon/tesseract/discussions), including the [trust model RFC](https://github.com/cryptuon/tesseract/discussions/18) and [upstream targets RFC](https://github.com/cryptuon/tesseract/discussions/19).
- Read [AGENTS.md](AGENTS.md) (commands, layout, conventions) and [CONTRIBUTING.md](CONTRIBUTING.md) (PR flow). Report vulnerabilities as described in [SECURITY.md](SECURITY.md).
- Looking for longer-term involvement? See the [talent hub](https://github.com/cryptuon/talent).

Cryptuon Research is community-driven, with no company behind it; mainnet and any token happen only by community consensus (see the [charter](https://github.com/cryptuon/.github/blob/main/CHARTER.md)).

## Contributors

Thanks to everyone who has contributed. Pick an issue labelled [`good first issue`](https://github.com/cryptuon/tesseract/issues?q=is%3Aopen+label%3A%22good+first+issue%22)
or browse the [roadmap board](https://github.com/orgs/cryptuon/projects/1) to join them.

[![Contributors](https://contrib.rocks/image?repo=cryptuon/tesseract)](https://github.com/cryptuon/tesseract/graphs/contributors)

See the [org-wide contributors wall](https://github.com/cryptuon/.github/blob/main/CONTRIBUTORS.md).

## Research

- **Paper:** *Towards Universal Atomic Composability: A Formal Model for Multi-Rollup Environments on Ethereum*, Dipankar Sarkar, Cryptuon Research ([arXiv:2311.00422](https://arxiv.org/abs/2311.00422), source in [sarkar-dipankar/tesseract-paper](https://github.com/sarkar-dipankar/tesseract-paper)). Mapping the formal model to the code and adding `CITATION.cff` is tracked in [#64](https://github.com/cryptuon/tesseract/issues/64).
- **Related work:** [CRATE: Cross-Rollup Atomic Transaction Execution](https://arxiv.org/abs/2502.04659).
- **Open questions:** safety and liveness across rollups with different finality ([#42](https://github.com/cryptuon/tesseract/issues/42)), the cost and value of the commit-reveal window ([#44](https://github.com/cryptuon/tesseract/issues/44)), a formal model of the buffer state machine ([#45](https://github.com/cryptuon/tesseract/issues/45)).
- The pitch deck is historical material in [docs/a16z-startup-school/](docs/a16z-startup-school/).

---

## Reference

### Trust model

- **Swap groups.** Legs share a `swap_group_id` (up to 4 legs per group on one buffer). Only the account that added the first leg (or the owner) can add more legs, and a grouped leg can only be marked executed once every leg of its group is ready. `expire_swap_group` marks every unfinished leg in a group as expired once any leg passes its deadline, and those legs no longer count as ready. Groups are tracked per contract, so linking legs on *different* rollups is the relayer's job.
- **Commit-reveal.** A leg can be buffered as `keccak(payload ‖ secret)` and revealed later, so the payload bytes are not visible at buffering time. The contract stores the payload; it does not execute it, and the commitment is not yet bound to the tx id or chain ([#9](https://github.com/cryptuon/tesseract/issues/9)).
- **Resolution delay.** `resolve_dependency` requires at least 2 blocks (`MIN_RESOLUTION_DELAY`) after buffering, so buffering and resolving cannot happen in the same block.
- **Trust.** Accounts holding `RESOLVE_ROLE` decide when a leg is ready or executed. There is no bridge multisig, but there is also no cross-rollup proof yet, so the relayer operator is trusted for cross-chain atomicity. Refunds are state changes (`REFUNDED`); the buffer holds no funds. See the [trust model RFC](https://github.com/cryptuon/tesseract/discussions/18) and [#16](https://github.com/cryptuon/tesseract/issues/16).

### Intended use cases

These are design targets; none of them runs end-to-end yet.

- **Cross-chain agents and intents:** an agent runs a multi-L2 strategy as one swap group that completes everywhere or refunds everywhere; solvers coordinate multi-leg fills without exposing fillable intents; bots rebalance across L2s without a bridge.
- **Cross-chain DeFi:** arbitrage, liquidity rebalancing, cross-chain lending and governance across rollups.
- **Enterprise workflows:** payments and settlement, identity and state synchronisation across enterprise rollups.
- **Infrastructure:** coordination for bridge protocols, oracle networks, cross-chain DAOs and interoperability layers.

### Contracts

Runtime bytecode size with Vyper 0.3.10:

| Contract | Runtime size | Purpose |
|----------|------|---------|
| `TesseractBuffer.vy` | 12,363 bytes | Core transaction buffering, commit-reveal, swap groups |
| `AtomicSwapCoordinator.vy` | 8,271 bytes | Order book and swap coordination |
| `TesseractToken.vy` | 7,689 bytes | Draft ERC-20 (research code, token design withdrawn) |
| `TesseractStaking.vy` | 7,610 bytes | Draft staking contract (research code, token design withdrawn) |
| `FeeCollector.vy` | 6,706 bytes | Protocol fee collection and distribution |
| `RelayerRegistry.vy` | 9,065 bytes | Relayer bonding and management |
| `TesseractGovernor.vy` | 6,635 bytes | On-chain governance |

`TesseractSimple.vy`, `TesseractBufferFixed.vy` and `main.vy` are older prototypes ([#13](https://github.com/cryptuon/tesseract/issues/13)).

Other contract behaviour:
- **Time-bounded execution:** configurable coordination window (5-300 seconds, default 30).
- **Refund state:** expired swap-group legs become refundable; single transactions cannot reach a refundable state yet ([#5](https://github.com/cryptuon/tesseract/issues/5)).
- **Slippage bounds:** `AtomicSwapCoordinator` orders carry a minimum receive amount.
- **Roles:** `BUFFER_ROLE`, `RESOLVE_ROLE`, `ADMIN_ROLE`; the circuit breaker trips after 50 consecutive failures; emergency pause by the owner or `emergency_admin`.
- **No external calls** in `TesseractBuffer` state changes.

### Token design (withdrawn)

The earlier token design for Tesseract (TESS allocations, staking returns and holder fee discounts) has been withdrawn. Whether Tesseract ever has a token is for the community to decide by consensus, once it is ready for mainnet. Any token would be earned through contribution or protocol work and never sold, with no team, advisor or investor allocation, and the maintainer bound by the same rules as every contributor. Cryptuon Research is community-driven, with no company or legal entity behind it; a DAO will be formed as the community grows. See the [notice](https://tesseract.cryptuon.com/tokenomics).

- Draft token, staking, fee and governor contracts remain in `contracts/` as unaudited research code. They are not deployed and are not a token plan. Relayer bonding with slashing may stay as a design idea for securing the protocol, with no returns for token holders.

### Relayer

- Multi-chain provider with WebSocket + HTTP failover, finality tracking and nonce management modules.
- Event decoding and resolve/execute/expire calldata are wired; the coordinator resolves buffered legs on the origin chain after dependency readiness and the 2-block delay, executes ready swap groups, and expires timed-out groups.
- The listener starts at the configured deployment block, reads `safe` heads by default (or `finalized`, or `latest` with a confirmation delay), skips removed logs and resumes from persisted checkpoints ([#100](https://github.com/cryptuon/tesseract/pull/100)). Deployment block numbers in the shipped config are placeholders until a testnet deployment exists.
- Signing key comes from an encrypted keystore (`keystore_path` + `keystore_password_env`) or a hex key in the env var named by `private_key_env` ([#101](https://github.com/cryptuon/tesseract/pull/101)).
- Not proven end-to-end yet; runtime wiring and live-chain validation are still pending.
- Built with [ethers-rs](https://github.com/gakonst/ethers-rs) (deprecated upstream; alloy migration tracked in [#8](https://github.com/cryptuon/tesseract/issues/8)). Setup: [relayer/README.md](relayer/README.md).
- Terraform for an AWS deployment and Prometheus/Grafana config are included but have not been used for a live deployment.

### Networks

[`config/networks.json`](config/networks.json) has settings for Ethereum (Mainnet / Sepolia), Polygon (Mainnet / Amoy), Arbitrum (One / Sepolia), Optimism (Mainnet / Sepolia) and Base (Mainnet / Sepolia). Nothing is deployed on any of them.

### Integration examples

These show the intended contract API; they have not been run against a deployed buffer.

#### Atomic swap with commit-reveal
```python
from web3 import Web3
from eth_utils import keccak

w3 = Web3(Web3.HTTPProvider('YOUR_RPC_URL'))
buffer = w3.eth.contract(address="0x...", abi=buffer_abi)

# Phase 1: Commit (hides payload from MEV bots)
payload = b"swap_100_USDC_for_ETH"
secret = keccak(b"my_secret_salt")
commitment = keccak(payload + secret)

tx_id = keccak(b"unique_swap_id")
swap_group_id = keccak(b"atomic_group_1")

buffer.functions.buffer_transaction_with_commitment(
    tx_id,
    deployer_address,
    target_chain_address,
    commitment,
    bytes(32),  # No dependency
    int(time.time()) + 300,  # 5 min deadline
    swap_group_id,
    refund_recipient
).transact({'from': deployer_address})

# Phase 2: Reveal (after commitment is on-chain)
buffer.functions.reveal_transaction(
    tx_id, payload, secret
).transact({'from': deployer_address})

# Phase 3: Resolve (after MIN_RESOLUTION_DELAY blocks)
buffer.functions.resolve_dependency(tx_id).transact({'from': operator})
```

#### Multi-leg atomic swap
```python
# Create 3-way atomic swap: ETH -> USDC -> MATIC
swap_group_id = keccak(b"three_way_swap")
legs = [
    {"from": "ETH", "to": "USDC", "chain": "ethereum"},
    {"from": "USDC", "to": "MATIC", "chain": "polygon"},
    {"from": "MATIC", "to": "ETH", "chain": "arbitrum"},
]

for i, leg in enumerate(legs):
    tx_id = keccak(f"leg_{i}".encode())
    buffer.functions.buffer_transaction_with_commitment(
        tx_id, origin, target, commitment,
        bytes(32), deadline, swap_group_id, refund
    ).transact({'from': deployer})

# All legs must resolve for swap to complete
# If any fail, users can claim refunds after timeout
```

#### Creating swap orders
```python
coordinator = w3.eth.contract(address="0x...", abi=coordinator_abi)

# Create a swap order
order_id = coordinator.functions.create_swap_order(
    offer_token="0x...",      # USDC address
    offer_amount=1000 * 10**6,  # 1000 USDC
    want_token="0x...",       # WETH address
    want_amount=0.5 * 10**18,   # 0.5 ETH
    min_receive=0.48 * 10**18,  # 4% slippage tolerance
    deadline=int(time.time()) + 3600  # 1 hour
).transact({'from': maker})

# Taker fills the order
coordinator.functions.fill_swap_order(
    order_id, fill_amount=500 * 10**6  # Partial fill: 500 USDC
).transact({'from': taker})
```

### Testing

```bash
uv run pytest tests/ -v                         # full suite; Anvil tests skip when anvil is not installed
uv run pytest tests/test_compilation.py -v      # contract compilation
uv run pytest tests/test_tokenomics.py -v       # draft token/governance contracts
uv run pytest tests/test_defi_security.py -v    # commit-reveal, delay, swap groups, swap orders
uv run pytest tests/integration/ -v             # two-chain scenarios (requires anvil)
uv run pytest tests/integration/test_load.py -v # load tests (requires anvil)
```

| Category | Description |
|----------|-------------|
| `test_compilation.py` | All contracts compile |
| `test_tokenomics.py` | Token, staking, governance |
| `test_access_control.py` | Role-based permissions |
| `test_safety.py` | Emergency controls, circuit breaker |
| `test_defi_security.py` | Commit-reveal, resolution delay, swap groups, swap orders |
| `tests/integration/` | Two-chain scenarios on Anvil (not run in CI yet, [#14](https://github.com/cryptuon/tesseract/issues/14)) |

### Deployment (testnet only)

No deployment exists. The scripts target testnets; use a throwaway key, never a funded mainnet key.

```bash
export PRIVATE_KEY="0x..."
export SEPOLIA_RPC_URL="https://eth-sepolia.g.alchemy.com/v2/..."

uv run python scripts/deploy_simple.py sepolia
uv run python scripts/verify_on_explorer.py sepolia
uv run python scripts/health_check.py sepolia
```

Terraform for AWS (written, not used for a live deployment) is in [infrastructure/terraform/](infrastructure/terraform/README.md):

```bash
cd infrastructure/terraform
terraform init -backend-config=environments/staging/backend.tf
terraform apply -var-file=environments/staging/terraform.tfvars
```

| Component | Status |
|-----------|--------|
| Smart contracts | Compile; unit-tested on py-evm; known gaps in failure/refund paths (#5) |
| Rust relayer | Builds and unit-tested; not validated end-to-end on live chains |
| Test suite | Runs on py-evm in CI; Anvil integration tests not in CI |
| Monitoring stack | Config only (Prometheus/Grafana) |
| Terraform infrastructure | Written, not used for a live deployment |
| Testnet deployment | None |
| Security audit | None |

See the [production checklist](docs/PRODUCTION_DEPLOYMENT_CHECKLIST.md) for what a launch would require.

### Security

Not audited. Report findings as public issues with the `security` label, or privately when they must stay private; see [SECURITY.md](SECURITY.md) and the [security guidelines](docs/SECURITY_GUIDELINES.md). The relayer design uses AWS Secrets Manager for keys and Prometheus/Grafana/PagerDuty for alerting; today the relayer reads an encrypted keystore or a hex key from an env var ([#101](https://github.com/cryptuon/tesseract/pull/101)); Secrets Manager/KMS signing is not implemented.

### Performance

No reproducible gas report or relayer benchmark exists yet ([#11](https://github.com/cryptuon/tesseract/issues/11)). The one measured figure: `buffer_transaction` with a 64-byte payload uses about 360k gas on py-evm, mostly fresh storage writes (see `tests/test_integration.py::TestGasEstimation`). Earlier gas and throughput figures in this README were estimates and have been removed.

- **Payload limit:** `max_payload_size` defaults to 2048 bytes and can be lowered by the owner.
- **Indexed events** for log filtering; **EIP-1559 fee estimation** in the relayer.

### Documentation

| Document | Description |
|----------|-------------|
| [System Architecture](docs/SYSTEM_ARCHITECTURE.md) | Technical architecture and design patterns |
| [Deployment Guide](docs/DEPLOYMENT_GUIDE_UPDATED.md) | Contract deployment instructions |
| [API Documentation](docs/API_DOCUMENTATION_UPDATED.md) | API reference |
| [Security Guidelines](docs/SECURITY_GUIDELINES.md) | Security practices |
| [Terraform Infrastructure](infrastructure/terraform/README.md) | AWS deployment with Terraform |
| [Relayer Setup](relayer/README.md) | Rust relayer configuration |
| [Production Checklist](docs/PRODUCTION_DEPLOYMENT_CHECKLIST.md) | Launch requirements |

Code standards: Vyper per the [Vyper style guide](https://vyper.readthedocs.io/en/stable/style-guide.html), Python with black and ruff, Rust with `cargo fmt` and `cargo clippy -- -D warnings`; tests are required for behaviour changes.

---

## Part of Cryptuon Research

`tesseract` is one of [20 open-source blockchain-infrastructure projects](https://www.cryptuon.com/projects) from **[Cryptuon Research](https://www.cryptuon.com)**: blockchain theory, shipped as protocols.

**Related projects:** [Switchboard](https://switchboard.cryptuon.com/) · [Zig-EVM](https://zig-evm.cryptuon.com/) · [nklave](https://nklave.cryptuon.com/)

Docs: [docs.cryptuon.com/tesseract](https://docs.cryptuon.com/tesseract/) · Issues: [GitHub Issues](https://github.com/cryptuon/tesseract/issues) · X: [@cryptuon](https://x.com/cryptuon) · Contact: [contact@cryptuon.com](mailto:contact@cryptuon.com)

Licensed under [MIT](LICENSE).
