# Tesseract: Cross-Rollup Atomic Swap Protocol

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![Vyper](https://img.shields.io/badge/Vyper-0.3.10-blue.svg)](https://vyper.readthedocs.io/)
[![Rust](https://img.shields.io/badge/Rust-1.75+-orange.svg)](https://rust-lang.org)
[![Python](https://img.shields.io/badge/Python-3.11+-green.svg)](https://python.org)

**[🌐 Site](https://tesseract.cryptuon.com/) · [📚 Docs](https://docs.cryptuon.com/tesseract/) · [🗺️ Roadmap](ROADMAP.md) · [🔬 Cryptuon Research](https://github.com/cryptuon)**

**Tesseract is a cross-rollup atomic swap coordination protocol for Ethereum L2s.** Each rollup runs a `TesseractBuffer` contract that records swap legs, hides payloads with commit-reveal, enforces a minimum block delay before resolution, and groups legs into deadline-bounded swap groups. A relayer watches the buffers and resolves legs once every leg in a group is ready.

> **Status: alpha, not audited, not deployed.** The Vyper contracts compile and have a py-evm test suite. The Rust relayer is a scaffold: event decoding and call encoding are still placeholders ([#7](https://github.com/cryptuon/tesseract/issues/7)), so the end-to-end flow does not run yet. Cross-rollup atomicity currently depends on the relayer that holds `RESOLVE_ROLE`; there is no on-chain cross-rollup proof. Do not use with real funds.
>
> **Token:** none exists. The draft token code in this repo is not deployed and has no value. Whether Tesseract ever has a token is for the community to decide by consensus; any token would be earned, never sold.

Tesseract is based on the research paper *Towards Universal Atomic Composability: A Formal Model for Multi-Rollup Environments on Ethereum* (Dipankar Sarkar, Cryptuon Research); the pitch deck is in [docs/a16z-startup-school/](docs/a16z-startup-school/). See [ROADMAP.md](ROADMAP.md) for direction.

## Why cross-rollup atomicity matters

Agents, intent solvers and DeFi protocols increasingly act across several L2s in one logical action. If one leg lands and another does not, the actor is left holding a half-finished position. Tesseract's goal is an all-or-nothing outcome for a group of legs on different rollups.

What the contracts do today, and what they do not:

- **Swap groups.** Legs share a `swap_group_id` (up to 4 legs per group on one buffer). Only the account that added the first leg (or the owner) can add more legs, and a grouped leg can only be marked executed once every leg of its group is ready. `expire_swap_group` marks every unfinished leg in a group as expired once any leg passes its deadline, and those legs no longer count as ready. Groups are tracked per contract, so linking legs on *different* rollups is the relayer's job.
- **Commit-reveal.** A leg can be buffered as `keccak(payload ‖ secret)` and revealed later, so the payload bytes are not visible at buffering time. The contract stores the payload; it does not execute it, and the commitment is not yet bound to the tx id or chain ([#9](https://github.com/cryptuon/tesseract/issues/9)).
- **Resolution delay.** `resolve_dependency` requires at least 2 blocks (`MIN_RESOLUTION_DELAY`) after buffering, so buffering and resolving cannot happen in the same block.
- **Trust model.** Accounts holding `RESOLVE_ROLE` decide when a leg is ready or executed. There is no bridge multisig, but there is also no cross-rollup proof yet, so the relayer operator is trusted for cross-chain atomicity. Refunds are state changes (`REFUNDED`); the buffer holds no funds. See the RFC discussion on the trust model.

## Intended use cases

These are design targets; none of them runs end-to-end yet.

### Cross-Chain Agent & Intent Execution
Give autonomous agents and intent solvers all-or-nothing cross-rollup execution:
- **Agent Strategies**: An agent executes a multi-L2 strategy as one atomic swap group — it completes everywhere or refunds everywhere, never mid-flight
- **Intent Settlement**: Declare a desired cross-chain outcome and deadline; Tesseract resolves it atomically or refunds cleanly
- **Solver Networks**: Solvers coordinate multi-leg fills across rollups without exposing fillable intents to MEV
- **Automated Rebalancing**: Bots rebalance positions across L2s atomically, with no bridge and no stranded-capital risk

### Cross-Chain DeFi Operations
Execute atomic transactions across multiple rollups for DeFi protocols:
- **Arbitrage**: Execute simultaneous trades across Ethereum, Polygon, and Arbitrum
- **Liquidity Management**: Rebalance liquidity pools across multiple chains atomically
- **Cross-Chain Lending**: Coordinate collateral deposits and borrows across rollups
- **Multi-Chain Governance**: Execute governance decisions across multiple networks

### Enterprise Cross-Chain Workflows
Enable complex business logic across blockchain networks:
- **Supply Chain**: Track and verify goods across multiple blockchain networks
- **Identity Management**: Synchronize identity states across enterprise rollups
- **Payment Rails**: Coordinate payments and settlements across different networks
- **Data Synchronization**: Ensure consistent state across multi-chain applications

### Infrastructure and Protocol Integration
Build robust cross-chain infrastructure:
- **Bridge Protocols**: Coordinate secure asset transfers between rollups
- **Oracle Networks**: Synchronize data feeds across multiple chains
- **Cross-Chain DAOs**: Enable governance across multiple blockchain networks
- **Interoperability Layers**: Build universal compatibility between rollups

## Quick Start

```bash
# Clone and setup environment
git clone https://github.com/cryptuon/tesseract.git
cd tesseract
uv sync

# Verify contract compilation
uv run pytest tests/test_compilation.py -v

# Run full test suite
uv run pytest tests/ -v

# Deploy to a testnet (needs your own RPC URL and a throwaway testnet key)
uv run python scripts/deploy_simple.py sepolia
```

**Documentation**: [docs/](docs/) | **API Reference**: [docs/API_DOCUMENTATION_UPDATED.md](docs/API_DOCUMENTATION_UPDATED.md) | **Contributing**: [CONTRIBUTING.md](CONTRIBUTING.md)

## Core Features

### Contract features
- **Commit-reveal**: payloads can be committed as a hash and revealed later
- **Resolution delay**: at least 2 blocks between buffering and resolution
- **Swap groups**: up to 4 legs per group; a timed-out group can be expired as a whole
- **Slippage bounds**: `AtomicSwapCoordinator` orders carry a minimum receive amount

### Cross-Rollup Coordination
- **Dependencies**: a leg can depend on another leg being READY first
- **Time-bounded execution**: configurable coordination window (5-300 seconds, default 30)
- **Refund state**: expired swap-group legs become refundable; single transactions cannot reach a refundable state yet ([#5](https://github.com/cryptuon/tesseract/issues/5))

### Relayer (Rust, scaffold)
- Multi-chain provider with WebSocket + HTTP failover, finality tracking and nonce management modules
- Event decoding and resolve/execute/expire calldata are wired; the coordinator resolves buffered legs on the origin chain after dependency readiness and the 2-block delay, executes ready swap groups, and expires timed-out groups
- Not production-proven end-to-end yet; runtime wiring and live-chain validation are still pending
- Terraform for an AWS deployment is included but has not been used for a live deployment

### Token design (withdrawn)
The earlier token design for Tesseract (TESS allocations, staking returns and holder fee discounts) has been withdrawn. Whether Tesseract ever has a token is for the community to decide by consensus, once it is ready for mainnet. Any token would be earned through contribution or protocol work and never sold, with no team, advisor or investor allocation, and the maintainer bound by the same rules as every contributor. Cryptuon Research is community-driven, with no company or legal entity behind it; a DAO will be formed as the community grows. See the [notice](https://tesseract.cryptuon.com/tokenomics).
- Draft token, staking, fee and governor contracts remain in `contracts/` as unaudited research code. They are not deployed and are not a token plan. Relayer bonding with slashing may stay as a design idea for securing the protocol, with no returns for token holders.

### Multi-Network Support
- **Ethereum** (Mainnet / Sepolia)
- **Polygon** (Mainnet / Amoy)
- **Arbitrum** (One / Sepolia)
- **Optimism** (Mainnet / Sepolia)
- **Base** (Mainnet / Sepolia)

## Architecture

```
┌─────────────────────────────────────────────────────────────────────────────┐
│                              Tesseract Protocol                              │
├─────────────────────────────────────────────────────────────────────────────┤
│                                                                              │
│  ┌──────────────┐    ┌──────────────┐    ┌──────────────┐    ┌───────────┐  │
│  │  Ethereum    │    │   Polygon    │    │   Arbitrum   │    │  Optimism │  │
│  │  Sepolia     │    │    Amoy      │    │   Sepolia    │    │  Sepolia  │  │
│  └──────┬───────┘    └──────┬───────┘    └──────┬───────┘    └─────┬─────┘  │
│         │                   │                   │                  │        │
│         └───────────────────┴───────────────────┴──────────────────┘        │
│                                     │                                        │
│                          ┌──────────▼──────────┐                            │
│                          │    Rust Relayer     │                            │
│                          │  ┌───────────────┐  │                            │
│                          │  │ Chain Listener│  │                            │
│                          │  │ Coordination  │  │                            │
│                          │  │ TX Sender     │  │                            │
│                          │  └───────────────┘  │                            │
│                          └──────────┬──────────┘                            │
│                                     │                                        │
│  ┌──────────────────────────────────┼──────────────────────────────────┐    │
│  │                    Smart Contracts (Vyper)                          │    │
│  │  ┌─────────────────┐  ┌─────────────────┐  ┌─────────────────────┐  │    │
│  │  │ TesseractBuffer │  │ SwapCoordinator │  │  Draft (withdrawn)  │  │    │
│  │  │ • Buffer TX     │  │ • Create Order  │  │ • TESS Token        │  │    │
│  │  │ • Commit-Reveal │  │ • Fill Order    │  │ • Staking           │  │    │
│  │  │ • Swap Groups   │  │ • Slippage      │  │ • Fee Collector     │  │    │
│  │  │ • Refunds       │  │ • Partial Fills │  │ • Governance        │  │    │
│  │  └─────────────────┘  └─────────────────┘  └─────────────────────┘  │    │
│  └─────────────────────────────────────────────────────────────────────┘    │
│                                                                              │
└─────────────────────────────────────────────────────────────────────────────┘
```

**Smart contracts** (runtime bytecode size with Vyper 0.3.10):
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

**Rust relayer (scaffold):** chain listener, coordination engine, transaction sender with retries, PostgreSQL state and Prometheus metrics modules. See the status note above.

## Documentation

| Document | Description |
|----------|-------------|
| [System Architecture](docs/SYSTEM_ARCHITECTURE.md) | Technical architecture and design patterns |
| [Deployment Guide](docs/DEPLOYMENT_GUIDE_UPDATED.md) | Contract deployment instructions |
| [API Documentation](docs/API_DOCUMENTATION_UPDATED.md) | Complete API reference |
| [Security Guidelines](docs/SECURITY_GUIDELINES.md) | Security best practices |
| [Terraform Infrastructure](infrastructure/terraform/README.md) | AWS deployment with Terraform |
| [Relayer Setup](relayer/README.md) | Rust relayer configuration |
| [Production Checklist](docs/PRODUCTION_DEPLOYMENT_CHECKLIST.md) | Production deployment checklist |

## Development Setup

### Prerequisites
- **Python 3.11+**: Vyper compiler and testing
- **Rust 1.75+**: Relayer development (optional)
- **uv**: Python package manager
- **Anvil**: Local testing (install via Foundry)

### Installation
```bash
# Clone repository
git clone https://github.com/cryptuon/tesseract.git
cd tesseract

# Install Python dependencies
uv sync

# Verify installation
uv run python -c "import vyper; print(f'Vyper: {vyper.__version__}')"

# Build Rust relayer (optional)
cd relayer && cargo build --release
```

### Local Development
```bash
# Run all tests
uv run pytest tests/ -v

# Run specific test file
uv run pytest tests/test_compilation.py -v

# Deploy to testnet
uv run python scripts/deploy_simple.py sepolia

# Build and run relayer
cd relayer && cargo run --release
```

## Integration Examples

### Atomic Swap with MEV Protection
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

### Multi-Leg Atomic Swap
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

### Creating Swap Orders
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

## Testing

### Test Suite
```bash
# Run full test suite
uv run pytest tests/ -v
# Result: 133 passed, 2 xfailed (#5), 23 skipped (the Anvil tests skip when anvil is not installed)

# Run specific test categories
uv run pytest tests/test_compilation.py -v      # Contract compilation
uv run pytest tests/test_tokenomics.py -v       # Tokenomics contracts
uv run pytest tests/test_defi_security.py -v    # DeFi security features

# Run integration tests (requires Anvil)
uv run pytest tests/integration/ -v

# Run load tests
uv run pytest tests/integration/test_load.py -v
```

### Test Categories
| Category | Description |
|----------|-------------|
| `test_compilation.py` | All contracts compile |
| `test_tokenomics.py` | Token, staking, governance |
| `test_access_control.py` | Role-based permissions |
| `test_safety.py` | Emergency controls, circuit breaker |
| `test_defi_security.py` | Commit-reveal, resolution delay, swap groups, swap orders |
| `tests/integration/` | Two-chain scenarios on Anvil (not run in CI yet, [#14](https://github.com/cryptuon/tesseract/issues/14)) |

## Deployment

### Contract Deployment
```bash
# Configure environment (testnet only; use a throwaway key, never a funded mainnet key)
export PRIVATE_KEY="0x..."
export SEPOLIA_RPC_URL="https://eth-sepolia.g.alchemy.com/v2/..."

# Deploy to Sepolia
uv run python scripts/deploy_simple.py sepolia

# Verify on block explorer
uv run python scripts/verify_on_explorer.py sepolia

# Health check
uv run python scripts/health_check.py sepolia
```

### Infrastructure Deployment (AWS)
```bash
cd infrastructure/terraform

# Deploy staging
terraform init -backend-config=environments/staging/backend.tf
terraform apply -var-file=environments/staging/terraform.tfvars

# Deploy production
terraform init -backend-config=environments/production/backend.tf
terraform apply -var-file=environments/production/terraform.tfvars
```

### Status
| Component | Status |
|-----------|--------|
| Smart contracts | Compile; unit-tested on py-evm; known gaps in failure/refund paths (#5) |
| Rust relayer | Scaffold; compiles, not functional end-to-end (#7) |
| Test suite | 133 passing on py-evm; Anvil integration tests not in CI |
| Monitoring stack | Config only (Prometheus/Grafana) |
| Terraform infrastructure | Written, not used for a live deployment |
| Testnet deployment | None |
| Security audit | None |

See [Production Checklist](docs/PRODUCTION_DEPLOYMENT_CHECKLIST.md) for complete requirements.

## Security

### Contract Security Features
- **Commit-reveal**: payload bytes are hidden until the reveal transaction
- **Resolution delay**: 2-block minimum between buffering and resolution
- **No external calls** in `TesseractBuffer` state changes
- **Slippage bounds** on swap orders

### Smart Contract Security
- **Vyper Language**: Built-in overflow protection, no inheritance complexity
- **Role-Based Access**: Granular permissions (BUFFER_ROLE, RESOLVE_ROLE, ADMIN_ROLE)
- **Circuit Breaker**: Auto-triggers after 50 consecutive failures
- **Emergency Pause**: Instant halt by owner or emergency_admin

### Operational Security
- **Secrets Management**: AWS Secrets Manager for private keys
- **Monitoring**: Prometheus metrics + Grafana dashboards + PagerDuty alerts
- **Multi-RPC Failover**: Automatic provider switching on failures

**Security audit status**: not audited. Report findings as public issues with the `security` label, or privately when they must stay private; see [SECURITY.md](SECURITY.md).

See [Security Guidelines](docs/SECURITY_GUIDELINES.md) for detailed information.

## Performance

No reproducible gas report or relayer benchmark exists yet ([#11](https://github.com/cryptuon/tesseract/issues/11)). The one measured figure: `buffer_transaction` with a 64-byte payload uses about 360k gas on py-evm, mostly fresh storage writes (see `tests/test_integration.py::TestGasEstimation`). Earlier gas and throughput figures in this README were estimates and have been removed.

- **Payload limit**: `max_payload_size` defaults to 2048 bytes and can be lowered by the owner
- **Indexed events** for log filtering
- **EIP-1559 fee estimation** in the relayer

## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md); pick an issue from the [roadmap board](https://github.com/orgs/cryptuon/projects/1).

```bash
# Development workflow
git checkout -b feature/my-feature
uv sync --all-extras
uv run pytest tests/ -v
uv run black .
# Submit PR
```

### Code Standards
- **Vyper**: Follow [Vyper Style Guide](https://vyper.readthedocs.io/en/stable/style-guide.html)
- **Python**: Format with [Black](https://black.readthedocs.io/)
- **Rust**: Format with `cargo fmt`, lint with `cargo clippy`
- **Tests**: Required for all new functionality

## Contributors

Thanks to everyone who has contributed. Pick an issue labelled [`good first issue`](https://github.com/cryptuon/tesseract/issues?q=is%3Aopen+label%3A%22good+first+issue%22)
or browse the [roadmap board](https://github.com/orgs/cryptuon/projects/1) to join them.

[![Contributors](https://contrib.rocks/image?repo=cryptuon/tesseract)](https://github.com/cryptuon/tesseract/graphs/contributors)

See the [org-wide contributors wall](https://github.com/cryptuon/.github/blob/main/CONTRIBUTORS.md).

## License

MIT. See [LICENSE](LICENSE).

## Roadmap

Tesseract is alpha. Before any testnet launch it needs the failure/refund paths fixed (#5), a working relayer (#7), a trust model that does not rely on a single relayer, and an audit. Open work is on the [roadmap board](https://github.com/orgs/cryptuon/projects/1); longer-term direction is in [ROADMAP.md](ROADMAP.md).

## Acknowledgments

- **Foundational research**: *Towards Universal Atomic Composability: A Formal Model for Multi-Rollup Environments on Ethereum*, Dipankar Sarkar, Cryptuon Research ([deck](docs/a16z-startup-school/)).
- Related work: [CRATE Protocol](https://arxiv.org/html/2502.04659v1) research on cross-rollup atomic transaction execution
- Smart contracts built with [Vyper](https://vyper.readthedocs.io/)
- Relayer built with [ethers-rs](https://github.com/gakonst/ethers-rs) (deprecated upstream; alloy migration tracked in [#8](https://github.com/cryptuon/tesseract/issues/8))
- Infrastructure powered by [Terraform](https://terraform.io/) and AWS

## Support & Community

- **Documentation**: [docs/](docs/)
- **Issues**: [GitHub Issues](https://github.com/cryptuon/tesseract/issues)
- **Discussions**: [GitHub Discussions](https://github.com/cryptuon/tesseract/discussions)
- **Security reports**: [SECURITY.md](SECURITY.md)
- **X**: [@cryptuon](https://x.com/cryptuon)

---

**Built for the multi-rollup future**

---

## Part of Cryptuon Research

`tesseract` is one of [20 open-source blockchain-infrastructure projects](https://www.cryptuon.com/projects) from **[Cryptuon Research](https://www.cryptuon.com)** — blockchain theory, shipped as protocols.

**Related projects:** [Switchboard](https://switchboard.cryptuon.com/) · [Zig-EVM](https://zig-evm.cryptuon.com/) · [nklave](https://nklave.cryptuon.com/)

Docs: [docs.cryptuon.com/tesseract](https://docs.cryptuon.com/tesseract/) · Contact: [contact@cryptuon.com](mailto:contact@cryptuon.com)
