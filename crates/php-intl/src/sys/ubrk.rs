// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The break iterator kinds and rule sources the Rust engine
//! ([`crate::rbbi`]) does not take: compiling rule source
//! (`new IntlRuleBasedBreakIterator($rules)`, the accepted gap) and a
//! kind it has no rules for fail with `U_UNSUPPORTED_ERROR`, so no value
//! of [`BreakIterator`] is ever made.

use std::sync::Arc;

use super::Never;
use crate::error::UErrorCode;
use crate::ffi::UParseError;

/// `UBRK_DONE`.
pub const DONE: i32 = -1;

/// A break iterator the Rust engine cannot run (never constructed).
#[derive(Debug)]
pub struct BreakIterator(Never);

impl BreakIterator {
    /// `ubrk_open(type, locale)` without text.
    ///
    /// # Errors
    /// Always `U_UNSUPPORTED_ERROR`.
    pub fn open(_ty: i32, _locale: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `ubrk_open(type, NULL)`.
    ///
    /// # Errors
    /// Always `U_UNSUPPORTED_ERROR`.
    pub fn open_default(_ty: i32) -> Result<Self, UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `ubrk_openRules(rules)`.
    ///
    /// # Errors
    /// Always `U_UNSUPPORTED_ERROR`.
    pub fn open_rules(_rules: &[u16]) -> Result<Self, (UErrorCode, UParseError)> {
        Err((UErrorCode::UNSUPPORTED_ERROR, UParseError::default()))
    }

    /// `ubrk_openBinaryRules(rules)`.
    ///
    /// # Errors
    /// Always `U_UNSUPPORTED_ERROR`.
    pub fn open_binary_rules(_rules: Arc<[u8]>) -> Result<Self, UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `ubrk_setText()` over UTF-16.
    ///
    /// # Errors
    /// None: no value exists.
    pub fn set_text_u16(&mut self, _text: Arc<[u16]>) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ubrk_clone()`.
    ///
    /// # Errors
    /// None: no value exists.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }

    /// `ubrk_setUText()` over UTF-8.
    ///
    /// # Errors
    /// None: no value exists.
    pub fn set_text(&mut self, _bytes: Arc<[u8]>) -> Result<(), (UErrorCode, bool)> {
        self.0.any()
    }

    /// `ubrk_first()`.
    pub fn first(&mut self) -> i32 {
        self.0.any()
    }

    /// `ubrk_last()`.
    pub fn last(&mut self) -> i32 {
        self.0.any()
    }

    /// `ubrk_next()`.
    pub fn next_boundary(&mut self) -> i32 {
        self.0.any()
    }

    /// `ubrk_previous()`.
    pub fn previous(&mut self) -> i32 {
        self.0.any()
    }

    /// `ubrk_current()`.
    #[must_use]
    pub fn current(&self) -> i32 {
        self.0.any()
    }

    /// `ubrk_following()`.
    pub fn following(&mut self, _o: i32) -> i32 {
        self.0.any()
    }

    /// `ubrk_preceding()`.
    pub fn preceding(&mut self, _o: i32) -> i32 {
        self.0.any()
    }

    /// `ubrk_isBoundary()`.
    pub fn is_boundary(&mut self, _o: i32) -> bool {
        self.0.any()
    }

    /// `ubrk_getRuleStatus()`.
    pub fn rule_status(&mut self) -> i32 {
        self.0.any()
    }

    /// `ubrk_getRuleStatusVec()`.
    ///
    /// # Errors
    /// None: no value exists.
    pub fn rule_status_vec(&mut self) -> Result<Vec<i32>, UErrorCode> {
        self.0.any()
    }

    /// `ubrk_getLocaleByType()`.
    ///
    /// # Errors
    /// None: no value exists.
    pub fn locale_by_type(&self, _ty: i32) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// `ubrk_getBinaryRules()`.
    ///
    /// # Errors
    /// None: no value exists.
    pub fn binary_rules(&mut self) -> Result<Vec<u8>, UErrorCode> {
        self.0.any()
    }
}
