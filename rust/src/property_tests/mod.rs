//! Property-based tests for Luna's Rust core.
//!
//! Every historical Rust bug (`BUG-R*`) and core implicit invariant (`INV-R*`)
//! is exercised with deterministic seeded randomization and automatic shrinking.

pub(crate) mod harness;
mod additional_bug_props;
mod directives_props;
mod memory_and_group_props;
mod sqlite_and_transfer_props;
mod timeline_props;
