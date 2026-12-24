// SPDX-License-Identifier: MIT OR Apache-2.0

//! The parts of the Keitora native messaging host that do no I/O of their
//! own and touch no Windows API: the browser's framing ([`native`]) and what
//! the host does with each message ([`route`]).
//!
//! They are a library so that the fuzz targets in `fuzz/` (ADR-0034) can
//! reach them on any platform; the host's binary (`src/main.rs`) is their
//! only other user. It is not an API for anything else, and it is never
//! published.

#![forbid(unsafe_code)]

pub mod native;
pub mod route;
