# Security Policy

Tesseract is alpha software. The contracts have not been audited and are not deployed with real funds.

## Reporting a vulnerability

Tesseract is pre-launch. Security findings are tracked in **public issues** on purpose, so that fixes and discussion stay visible.

1. **Default:** open an issue with the `security` label: https://github.com/cryptuon/tesseract/issues/new
2. **If a finding must stay private** (for example, it affects a deployment someone else runs), use **[Report a vulnerability](https://github.com/cryptuon/tesseract/security/advisories/new)** instead, or email **contact@cryptuon.com** with the subject line `SECURITY: tesseract`.

Expect an initial acknowledgement within 72 hours.

Please include:

- A description of the vulnerability and its impact (for example: a leg can be marked READY without its dependency, a refund can be claimed twice, the relayer can be tricked into resolving the wrong transaction)
- Steps to reproduce, ideally a failing test in `tests/` or a script against a local Anvil node
- The commit you tested
- Any mitigation you have in mind

## Coordinated disclosure

We will work with you to confirm the issue, agree on severity, and prepare a fix. We ask that you:

- If you reported privately, give us a reasonable window to ship a fix before disclosing it publicly
- Test only against local chains (py-evm, Anvil) or your own testnet deployments, never against other people's contracts or infrastructure
- Do not use a vulnerability beyond what is needed to demonstrate it

We credit reporters in the release notes unless they prefer to stay anonymous. There is no bug bounty at this time.

## Scope

In scope: the Vyper contracts in `contracts/`, the Rust relayer in `relayer/`, and the deployment and operations scripts in `scripts/`.

Out of scope: third-party dependencies (please report upstream first), the documentation and marketing websites, and issues caused by misconfigured user infrastructure.

## Supported versions

Fixes land on `main`. There are no tagged releases yet.
