//! Darts rules, events, statistics and checkouts.
//!
//! This crate performs no I/O, has no UI and reads no clock. Randomness and
//! time are always passed in from outside so behaviour is repeatable.

pub mod checkout;
pub mod dart;
pub mod event;
pub mod stats;
pub mod totals;
pub mod x01;
