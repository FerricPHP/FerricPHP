// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The service objects that used to wrap ICU's C API, now in Rust.
//!
//! ICU is no longer linked. The wrappers keep their signatures so their
//! callers do not change: those with a Rust implementation (`ubidi`,
//! `ureldatefmt`, `uset`, `utext`, `loc`) run it; the rest have a handle
//! that holds [`Never`], so no handle can be made, their constructors fail
//! with `U_UNSUPPORTED_ERROR` and their methods are unreachable.
//! The one `unsafe` block left is `loc::lc_messages`'s `setlocale` query.
#![allow(unsafe_code)]

pub mod loc;
pub mod rbt;
pub mod rbt_pars;
pub mod transreg;
pub mod tridpars;
pub mod ubidi;
pub mod ubrk;
pub mod ucal;
pub mod udat;
pub mod udatpg;
pub mod umsg;
pub mod unumf;
pub mod ureldatefmt;
pub mod ures;
pub mod uset;
pub mod utext;
pub mod utrans;

/// The empty type of a handle whose service is not implemented yet: a
/// value of it cannot exist, so code holding one is unreachable.
#[derive(Debug, Clone, Copy)]
pub enum Never {}

impl Never {
    /// Any type: the match on an empty type has no arms.
    pub fn any<T>(self) -> T {
        match self {}
    }
}

/// The name `rbbi::compile` knows it by.
pub(crate) use uset as uspoof;
