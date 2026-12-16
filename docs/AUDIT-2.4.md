---
type: audit
status: closed
topic: [c402, protocol, security, rust]
audit_of: MCPVOT/c402 @ 3e2630b (v2.3.0) + rust/c402
result: v2.4.0
auditor: MCPVOT seat (mcpvot)
---

# c402 2.3 / 2.4 review

Scope: the whole tree after the 2.2 release (`34dd1ab`), the 2.3.0 toolchain and test
work, and the new Rust core (`rust/c402`). Method: read every source and test file in
both languages, run lint / format / typecheck / coverage / clippy on both, audit the
dependency trees, and reproduce each suspected defect before changing anything.

Baseline: 101 TypeScript tests and 17 Rust tests green, `npm audit` reporting 7
vulnerabilities (2 critical, 2 high, 3 moderate) in the vitest 2 tree.

## Summary

| ID | Finding | Severity | Money at risk | Fixed in |
|---|---|---|---|---|
| B1 | Store outage on the settlement claim reported as `claim_lost` (200, no retry) | Critical | Yes: paid, never granted | 2.3.0 |
| B2 | `UpstashRestStore.put` reported an outage as "nonce already exists" | Low | No: wrong error, still failed | 2.3.0 |
| B3 | `activateTier` stored a >40-day tier under a fixed 40-day TTL | Low | No: record lost early | 2.3.0 |
| B4 | Next.js gateway let a store failure during `deduct` escape as an unhandled rejection (500) instead of fail-closed 503 | Medium | No: request refused, but not as the contract says | 2.4.0 |
| B5 | 7 dependency advisories (2 critical) in the dev toolchain | High (supply chain) | No | 2.3.0 |
| B6 | Rust core claimed MSRV 1.75 while `uuid 1.29` needs 1.89 | Build | No | 2.4.0 |
| B7 | `manual_is_multiple_of` clippy failure on CI's stable toolchain | Build | No | 2.4.0 |

## B1 - claim outage collapsed into `claim_lost` (Critical, fixed 2.3.0)

`SET ... NX` returns nil both when the key exists and when the call itself failed.
`UpstashRestStore.claimOnce` turned the second case into `false`; `settleAndGrant`
mapped `false` to `claim_lost`, which the webhook adapter answers `200` (no retry).
A payment for a real challenge would be acknowledged and dropped during an outage -
the same failure family 2.2 fixed for the lookup path.

Fix: `claimOnce` throws when the call failed (only a nil from a healthy store is
`false`), and `settleAndGrant` returns `store_unavailable` whenever the store reports
itself unavailable after a `false` claim. Regressions in `tests/upstash.test.ts`
("a store outage on claimOnce is store_unavailable, not claim_lost" and the two
store-shape variants). The Rust core cannot express the bug: `claim_once` returns
`Result<bool, StoreError>` - `Err` is an outage, `Ok(false)` is a lost race.

## B2 / B3 - wrong error, wrong TTL (fixed 2.3.0)

* `put` split the two nils: duplicate nonce vs store unavailable.
* `activateTier` now sizes the record TTL from the activation length
  (`max(TIER_TTL, (days + 1) * 86400)`), regression in `tests/subscriptions.test.ts`.

## B4 - gateway `deduct` outage (Medium, fixed 2.4.0)

`checkC402` read the balance inside a `try`, then called `ledger.deduct()` outside one.
If the store failed between the two calls the rejection surfaced as an unhandled
error (500) instead of the documented fail-closed `503 + Retry-After + no-store`.
Fixed: the deduct is wrapped and returns the same `storeUnavailableResponse()` as the
other outage paths. Adapters are copy-paste files outside the TypeScript test project
(they import `next/server`); this path is reviewed by reading, not by a test.

## B5 - dependency advisories (High, fixed 2.3.0)

`npm audit` at 2.2.0: 7 vulnerabilities - `tinypool` (critical, prototype pollution
→ RCE), `vitest` (critical), `vite` (high), `source-map-js` (high), `esbuild`,
`@vitest/mocker`, `vite-node` (moderate), all in the vitest 2 test toolchain.
After upgrading to `vitest 5.1.2` + `@vitest/coverage-v8` and a fresh lockfile:
`npm audit` → **0 vulnerabilities**. CI now runs `npm audit --audit-level=high`
(`.github/workflows/security.yml`) plus `cargo audit` on both crates and CodeQL over
`javascript-typescript`.

## B6 / B7 - build claims corrected (fixed 2.4.0)

* CI's MSRV job failed on `rust core (msrv 1.75)`: `getrandom 0.4.4` (via
  `uuid 1.29.3`) needs edition 2024 and `uuid` declares `rust-version = 1.89.0`.
  The crate now declares 1.89 and the job runs 1.89.0; verified by running the suite
  on that toolchain (55 tests). `c402-verify` keeps 1.75.
* Clippy on CI's stable flagged `bytes.len() % 2 != 0` (two places) →
  `is_multiple_of`, which is available on the declared MSRV.

## Clean results (checked, not assumed)

| Check | Result |
|---|---|
| `eval` / `new Function` / dynamic code | none in `src`, `rust`, `adapters`, `examples`, `tests` |
| `unsafe` in Rust | none - `#![forbid(unsafe_code)]` on `rust/c402` |
| Secrets in the tree | only synthetic test constants (`test-secret-…`, `events-secret`, `demo-secret-never-use-this-in-production`) |
| `TODO` / `FIXME` / `HACK` | none in sources |
| Webhook checksum comparison | constant-time in TypeScript (`timingSafeEqual`) and Rust (manual constant-time compare over 32 bytes) |
| Receipt signature comparison | constant-time in both languages; shape and version checked before the MAC |
| Nonce charset | `[A-Za-z0-9_-]{8,128}` enforced in both; invalid nonces are unknown challenges, never sanitised |
| Amount math | integer centavos (`i64` / safe-integer), exact equality, no float path |
| Store key injection | every Redis key is `encodeURIComponent`-encoded; nonces are charset-restricted before they become keys |
| `npm audit` | 0 vulnerabilities (was 7) |
| `cargo audit` | in CI (`.github/workflows/security.yml`), advisory DB fresh at run time |
| Coverage | 93.4% statements / 89.3% branches / 98.1% lines, thresholds enforced |

## Test counts at the end of this review

* TypeScript: **127** tests (`npm test`), 13 files.
* Rust: `c402-verify` **17**, `c402` core **55** -> **72**.
* One receipt vector, asserted in three suites (`tests/receipt.test.ts`,
  `rust/c402/tests/receipt_test.rs`, `rust/c402-verify/tests/vector.rs`).
