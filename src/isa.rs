//! What is this?
//!
//! This module wraps the operations of the riscv64 instruction set. We
//! want upper layers to avoid hand-writing assembly as much as possible,
//! because assembly is error-prone and semantically unclear compared to
//! feature-named functions.
//!
//! This file is likewise a thin wrapper: it only re-exports the
//! operations of its internal submodules. In particular, this forwarding
//! is meant to flatten the internal tree structure, which may introduce
//! some naming conflicts.

pub mod csr;
pub mod fence;
pub mod reg;
