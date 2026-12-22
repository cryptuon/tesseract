# Contributing to Tesseract

Contributions to Tesseract, the cross-rollup atomic swap coordination protocol, are welcome. Start with [AGENTS.md](AGENTS.md) for the exact build, test and lint commands and the repository layout. The org-wide guide is at https://github.com/cryptuon/.github/blob/main/CONTRIBUTING.md.

## Pick an issue

- All open work is on the roadmap board: https://github.com/orgs/cryptuon/projects/1
- Labels:
  - [`good first issue`](https://github.com/cryptuon/tesseract/labels/good%20first%20issue): small, self-contained, good for a first contribution
  - [`help wanted`](https://github.com/cryptuon/tesseract/labels/help%20wanted): work the maintainers would welcome
  - [`agent-ready`](https://github.com/cryptuon/tesseract/labels/agent-ready): names the files involved and has "Done when" criteria; suitable for a coding agent
- Comment on the issue to claim it before you start, so two people do not do the same work.
- Keep each PR to one issue and link it with `Fixes #N`.
- Questions go in [Discussions Q&A](https://github.com/cryptuon/tesseract/discussions/categories/q-a). Design questions go in [Ideas](https://github.com/cryptuon/tesseract/discussions/categories/ideas).

## Development setup

Prerequisites: Python 3.11+, [uv](https://docs.astral.sh/uv/), Git. Rust (stable) for the relayer. Foundry's `anvil` for the integration tests (optional).

```bash
git clone https://github.com/<your-username>/tesseract.git
cd tesseract
uv sync --all-extras --python 3.11
uv run pytest tests/test_compilation.py -v
```

## Before you open a PR

```bash
uv run black --check .
uv run ruff check .
uv run pytest tests/ -v

# if you touched relayer/
cd relayer && cargo fmt --check && cargo clippy -- -D warnings && cargo test --all-features
```

## Code standards

- **Vyper contracts**: Vyper 0.3.10. Follow the [Vyper style guide](https://docs.vyperlang.org/en/stable/style-guide.html). Every external function that changes state needs an explicit access-control check. Remember that enum members start at 1 (see AGENTS.md).
- **Python**: black and ruff, configured in `pyproject.toml`.
- **Rust**: rustfmt and clippy with `-D warnings`.
- **Tests**: add a test for every behaviour change. Unit tests run on py-evm and must not need network access or keys.
- **Claims**: do not add performance, gas or latency figures to docs without a reproducible benchmark in the repo.

## Commit messages

Use clear, descriptive messages, for example:

- `feat: add expire_transaction for non-grouped legs`
- `fix: persist EXPIRED state in resolve_dependency`
- `docs: document the RESOLVE_ROLE trust model`
- `test: cover swap-group expiry with a READY leg`

## Types of contributions

- **Contracts**: bug fixes, failure and refund paths, gas measurement, security hardening
- **Relayer**: event decoding, call encoding, end-to-end flow against Anvil
- **Tests and CI**: Anvil integration tests in CI, property-based tests
- **Docs**: trust model, deployment guides, examples

## Security

Security findings go in public issues with the `security` label by default (findings are public on purpose while Tesseract is pre-launch). See [SECURITY.md](SECURITY.md) for the private option: GitHub private vulnerability reporting, or contact@cryptuon.com.

Never commit private keys, funded-account mnemonics, RPC URLs containing API keys, or `.env` files.

## Releasing

Maintainers only. Move the `[Unreleased]` entries in `CHANGELOG.md` under a new `## [X.Y.Z] - YYYY-MM-DD` heading, bump the version in `pyproject.toml` (and `relayer/Cargo.toml` if the relayer changed), and merge that to `main`.
Then tag the merge commit `vX.Y.Z` and push the tag (`git tag vX.Y.Z && git push origin vX.Y.Z`).
The release workflow creates the GitHub Release with that `CHANGELOG.md` section as its notes, and fails if the section is missing.
`testnet-*` tags are separate and still trigger the testnet deployment.

## Code of conduct

This project follows the Cryptuon [code of conduct](https://github.com/cryptuon/.github/blob/main/CODE_OF_CONDUCT.md).

## License

By contributing, you agree that your contributions are licensed under the MIT License.
