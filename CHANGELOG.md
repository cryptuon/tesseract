# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

No version has been tagged yet. This section describes the project as it stands (alpha, unaudited).

### Added

- Vyper contracts for cross-rollup atomic swaps: `TesseractBuffer` (commit-reveal
  coordination of transaction legs with dependencies and expiry) and
  `AtomicSwapCoordinator`.
- Rust relayer that decodes buffer events, resolves calldata and dispatches legs
  to the origin chain.
- Deployment, verification and health-check scripts for testnets.

### Changed

- The TESS token design is withdrawn: no fee discounts, staker fee share or
  supply claims. The token is design-only and left to the community.
- README and docs describe the current, tested state instead of production-ready claims.
- Relayer moved to sqlx 0.8 so it builds on current stable Rust.

### Fixed

- `TesseractBuffer` keeps swap groups together on execute and expiry, and
  restricts who can add legs (#56).
- `AtomicSwapCoordinator` uses unique fill ids, rejects free fills and rounds in
  the maker's favour (#55).
- Relayer coordination lifecycle and origin-chain dispatch (#53).
- `DependencyGraph` cleanup underflow on future timestamps (#43).
- Unset enum state is detected with `empty()`.
- Relayer reports the pending nonce count for each chain; `NonceManager::pending_count`
  always returned 0 before (#81).

[Unreleased]: https://github.com/cryptuon/tesseract/commits/main
