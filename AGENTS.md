# AGENTS.md

Guidance for AI coding agents working in this repository.

## Before changing anything
1. Read `CONFORMANCE.md` — the checklist every change is judged against.
2. Read the normative rule you are touching in `SPEC.md`.
3. Look at `tests/defects.test.ts`: a defect fix is a regression test first, then the fix.

## Hard invariants (a change that breaks one is not mergeable)
- `amountCents` / `amount_in_cents` are integer centavos; never pesos, never floats, never tolerance.
- Settlement order is fixed: status -> amount -> currency -> grace -> atomic claim -> grant -> audit patch.
- `claimOnce` is the only double-grant gate and must stay `SET ... NX` on real stores.
- A store outage is `store_unavailable` (503 + Retry-After): never `unknown_challenge`, never `claim_lost`,
  never a free grant.
- A failed grant releases the claim (`grant_failed`, retryable).
- Nonce charset `[A-Za-z0-9_-]{8,128}`; a value outside it is an unknown challenge, never sanitised.
- The receipt canonical form (`c402-receipt-v1`) is LF-only and shared byte-for-byte with `rust/c402-verify`.
  Changing it means a new version tag and both test vectors updated together.

## Gates (CI runs exactly these)
```bash
npm ci
npm run lint
npm run format:check
npm run typecheck
npm run test:coverage
npm run build
node examples/demo.mjs
cd rust/c402-verify && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd rust/c402 && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

Supply-chain gates (`.github/workflows/security.yml`, every PR + weekly): `npm audit --audit-level=high`,
`cargo audit` on both crates, CodeQL (`javascript-typescript`). A new dependency or advisory is a
review item, not a footnote.

MSRV: `rust/c402-verify` 1.75, `rust/c402` 1.89 (`uuid 1.29` / `getrandom 0.4`).

## Style
- Prettier owns formatting (no semicolons, single quotes, width 120). Do not hand-format.
- ESLint flat config: `consistent-type-imports`, `eqeqeq`, `prefer-const`. No `any` added silently.
- Comments explain WHY (a protocol rule or a proven defect), not what the line does.
- Do not claim a fix without a test that fails without it.
