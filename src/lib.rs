//! CodeTracer recorder for Tolk/TON smart contract programs.
//!
//! A recording compiles the program with the Tolk compiler ([`compile`]),
//! executes the compiled code on tycho-vm while observing every VM step
//! ([`execution`]), maps the positions the VM visits through the compiler's
//! debug marks ([`debug_info`]) and writes the result as a CodeTracer trace
//! ([`tracer`], [`recorder`]), decoding stack values to their source types
//! where it can ([`values`]). The observed execution is checked step by step
//! against the TON node's own emulator by [`oracle`].

pub mod compile;
pub mod debug_info;
pub mod execution;
pub mod oracle;
pub mod recorder;
pub mod replay;
pub mod sandbox;
pub mod tracer;
pub mod values;
