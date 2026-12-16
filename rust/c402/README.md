# c402 (Rust)

The Rust reference core for **c402** — HTTP 402 payment negotiation over Colombian
fiat rails (Wompi, PSE, Nequi, Daviplata, Bancolombia transfer). Amounts are
integer centavos; the protocol is `2.2`; receipts are `c402-receipt-v1`.

This crate is the counterpart of the TypeScript core in [`../../src`](../../src).
Both implement the same rules and assert the same receipt vector, so a receipt
signed by the TypeScript issuer verifies here (and the other way round).

## What it implements

| Module | Purpose |
|---|---|
| `challenge` | `create_challenge`, `settle_and_grant`, `authorize_retry` |
| `settlement` | `verify_settlement`: status, exact amount, currency, grace window |
| `ledger` | `StoreCreditLedger`: atomic `incr` with compensating rollback |
| `money` · `pricing` | centavos helpers; the published price ladder |
| `wompi` | `SHA-256(rawBody + secret)` checksum (constant time), event parsing, checkout URL |
| `http` | `X-402-Challenge` payload build/encode/parse with version negotiation |
| `discovery` | `/.well-known/c402.json` and the payment-status projection |
| `receipt` | `c402-receipt-v1` sign + verify, CRLF/BOM-safe text form |
| `gateway` | pure fail-closed allow / pay / unavailable decision |
| `stores::MemoryStore` | in-process `ChallengeStore` (`claim_once` is a real set-if-absent) |

## Quick start

```rust
use c402::challenge::{create_challenge, settle_and_grant, CreateChallengeOptions};
use c402::ledger::StoreCreditLedger;
use c402::types::SettlementEvent;
use c402::MemoryStore;

let store = MemoryStore::new();
let challenge = create_challenge(&store, "key-1", 250_000, 50, &CreateChallengeOptions::default()).unwrap();

// ...the buyer pays 2 500 COP in the browser; the provider webhooks:
let event = SettlementEvent {
    reference: format!("c402_{}", challenge.nonce),
    status: "APPROVED".into(),
    amount_in_cents: 250_000,
    currency: "COP".into(),
    transaction_id: "tx-001".into(),
};

let ledger = StoreCreditLedger::new(&store);
let result = settle_and_grant(&store, &ledger, &event, None);
assert!(result.is_ok());
```

## Store contract: `Err` is an outage, `Ok(false)` is a lost race

```rust
pub trait ChallengeStore {
    fn get(&self, nonce: &str) -> Result<Option<Challenge>, StoreError>;
    fn claim_once(&self, nonce: &str, ttl_seconds: i64) -> Result<bool, StoreError>;
    // ...
}
```

* `Err(StoreError)` — the store could not answer. `settle_and_grant` maps this to
  `SettleReason::StoreUnavailable` (HTTP 503 + `Retry-After`): the provider retries
  and a real payment is not dropped.
* `Ok(false)` from `claim_once` — another delivery won the claim
  (`SettleReason::ClaimLost`, HTTP 200 idempotent).

`SET ... NX` returns nil both when the key exists and when the call fails. A store
implementation must return `Err` on the second: collapsing them into `false` is the
defect 2.3.0 fixed in the TypeScript store.

## What is NOT in this crate

* No Upstash REST store, no HTTP framework adapters. The `ChallengeStore` trait is
  the seam for your backend; the TypeScript repo has `src/stores/upstash-rest.ts`
  and `adapters/next/` for reference.
* The API is synchronous. Wrap calls in `spawn_blocking` inside an async server if
  your store does blocking I/O.
* Rust is not yet published to crates.io; use it as a path/git dependency in this
  repository.

## Verify

```bash
cd rust/c402
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test          # 55 tests: challenge lifecycle, defects, receipts, wompi, http, discovery, store
```

The shared receipt vector (`35c7221a…e44d14`) is asserted in
`tests/receipt_test.rs`, in the TypeScript suite (`tests/receipt.test.ts`) and in
`rust/c402-verify/tests/vector.rs`. Change the canonical form on one side and all
three fail together.

License: MIT.
