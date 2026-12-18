//! Pure core of assay: catalog validation, compatibility planning, outcome
//! classification, claim scoring and report reduction. No filesystem, process,
//! clock, network or Harbor authority lives here.
#![no_std]

extern crate alloc;

pub mod catalog;
pub mod outcome;
pub mod plan;
pub mod report;

#[cfg(test)]
mod tests;
