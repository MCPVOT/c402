//! Store implementations. Implement [`crate::types::ChallengeStore`] for your
//! own backend (Redis, Postgres, ...); `MemoryStore` here is the in-process one.

pub mod memory;

pub use memory::MemoryStore;
