//! Embedded conditioned reflex core engine (protocol, rule pack compiler,
//! finite-state matcher, async streaming worker, deterministic tape miner,
//! and counterfactual causal auditor).

pub(super) mod audit;
pub(super) mod engine;
pub(super) mod mine;
pub(super) mod pack;
pub(super) mod protocol;
pub(super) mod state;

#[cfg(test)]
mod tests;
