//! The root of the workspace for the tests that read the sources of the
//! original and the corpora of its results. A package of the crate has
//! neither, so these tests do nothing outside the workspace.

use std::path::PathBuf;

/// The root of the workspace, or `None` in an unpacked package. Inside the
/// workspace a missing `upstream` folder is still an error of the test.
pub(crate) fn root() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.join("tests/PASSING.txt").is_file().then_some(root)
}
