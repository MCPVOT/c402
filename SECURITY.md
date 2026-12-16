# Security policy

c402 moves money. A defect here is not a broken page; it is a payment that is
granted twice, granted to the wrong caller, or taken and never granted.

## Supported versions

| Version | Supported |
|---|---|
| 2.4.x | yes |
| 2.3.x | yes |
| 2.2.x | yes |
| 2.1.x | no — four money-losing defects, see [docs/AUDIT-2.2.md](./docs/AUDIT-2.2.md) |
| 2.0.x and earlier | no |

Both implementations are in scope for reports: the TypeScript core (`src/`,
`adapters/next/`) and the Rust core (`rust/c402`, `rust/c402-verify`).

## Security gates in this repository

| Gate | Where | What it enforces |
|---|---|---|
| `npm audit --audit-level=high` | `.github/workflows/security.yml` (every PR + weekly) | no known high/critical advisory in the dependency tree |
| `cargo audit` (RustSec DB) | same workflow, on `rust/c402` and `rust/c402-verify` | no known advisory in the Rust dependency tree |
| CodeQL (`javascript-typescript`) | same workflow | static analysis of the TypeScript core and adapters |
| Dependabot (npm, cargo, actions) | `.github/dependabot.yml` | upgrade PRs, dev dependencies grouped |
| Coverage thresholds | `vitest.config.ts` (90/85/92/95) | a regression cannot be averaged away |
| `cargo clippy --all-targets -- -D warnings` | `.github/workflows/ci.yml` | lint gate on both Rust crates |
| ESLint (flat config, typescript-eslint) + Prettier | `eslint.config.js`, `npm run lint` / `format:check` | lint and format gate |

The latest review, with findings and clean results, is [docs/AUDIT-2.4.md](./docs/AUDIT-2.4.md)
(and [docs/AUDIT-2.2.md](./docs/AUDIT-2.2.md) for the 2.2 defects).

## Reporting a vulnerability

Use GitHub's private vulnerability reporting:

**https://github.com/MCPVOT/c402/security/advisories/new**

Do not open a public issue for a defect that can move money. Include:

- the version or commit,
- the smallest reproduction you have (a failing test is ideal),
- what an attacker gains: a double grant, a free call, a stolen challenge, a
  forged receipt, or a denial of settlement.

You will get an acknowledgement, an assessment, and a fix or a reasoned refusal.
Credit is given by work, in the advisory and the changelog, unless you ask
otherwise.

## In scope

- Settlement: amount, currency, status, grace window, ordering.
- The atomic claim and its release path.
- Challenge lifecycle: nonce entropy and charset, TTL, ownership, per-key cap.
- Receipts: canonical form, HMAC verification, version handling.
- Fail-closed behaviour when the store is unreachable.
- Anything that lets a caller obtain paid resources without a settled payment.
- The Rust core (`rust/c402`) and verifier (`rust/c402-verify`): same rules, plus any
  `unsafe` code (there is none; `#![forbid(unsafe_code)]`) or panic reachable from
  untrusted input.

## Out of scope

- Fraud on the provider side (Wompi, PSE, Nequi) or a compromised provider
  account. c402 verifies what the provider reports; it cannot audit the bank.
- A deployment that sets `failClosed: false`, uses `MemoryStore` across
  processes, or replaces `SET ... NX` with a plain `SET`. Those are documented
  as non-conformant, not as vulnerabilities.
- Denial of service by volume. The per-key cap is an anti-flood mitigation, not
  a rate limiter; put one in front.

## What never enters this repository

Provider secrets, receipt secrets, API keys, real transaction ids, customer
data, or a LUKS/disk passphrase. Tests use synthetic values only. If you find a
secret in the tree or in history, report it privately and do not quote it in an
issue.
