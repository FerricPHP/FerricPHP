// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
use super::ResetCell;

#[test]
fn a_new_cell_is_fresh_and_a_read_keeps_it_so() {
    let c = ResetCell::new(Some(1));
    assert_eq!(*c.borrow(), Some(1));
    assert!(!c.is_dirty());
    c.clear_with(|| None);
    c.restore_with(|| Some(9));
    assert_eq!(*c.borrow(), Some(1));
}

#[test]
fn a_write_is_cleared_then_put_back() {
    let c = ResetCell::new(Some(1));
    *c.borrow_mut() = Some(2);
    assert!(c.is_dirty());
    c.clear_with(|| None);
    assert_eq!(*c.borrow(), None);
    assert!(c.is_dirty());
    c.restore_with(|| Some(1));
    assert_eq!(*c.borrow(), Some(1));
    assert!(!c.is_dirty());
}

#[test]
fn mark_fresh_takes_the_value_as_the_fresh_state() {
    let c = ResetCell::new(None);
    *c.borrow_mut() = Some(3);
    c.mark_fresh();
    c.restore_with(|| None);
    assert_eq!(*c.borrow(), Some(3));
}
