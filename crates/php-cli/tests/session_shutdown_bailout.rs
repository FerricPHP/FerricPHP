// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The exit status after a fatal error while the session module ends the
//! request: 255 when it is caught (a save handler, the end of the script's
//! variables), 1 when it ends the shutdown of the module itself, whose state
//! no other request must see (GHSA-g3vh-838c-65v7; an FPM worker ends).
//! Expected: php-src master (8.7.0-dev) and 8.5.4 with `-n`.

use std::path::Path;
use std::process::Command;

#[test]
fn a_fatal_error_at_the_end_of_the_session() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/session_shutdown_bailout.php");
    for (at, keep, status, message) in [
        ("stream", "kept", 255, "bailout in close"),
        ("stream", "released", 1, "bailout in close"),
        ("stream", "global", 255, "bailout in close"),
        ("destructor", "kept", 255, "bailout in destructor"),
        ("destructor", "released", 255, "bailout in destructor"),
        ("destructor", "global", 255, "bailout in destructor"),
        ("close handler", "kept", 255, "bailout in close handler"),
        ("close handler", "released", 255, "bailout in close handler"),
        ("write handler", "kept", 255, "bailout in write handler"),
        ("write handler", "released", 255, "bailout in write handler"),
        ("none", "kept", 0, ""),
        ("none", "released", 0, ""),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
            .arg(&script)
            .args([at, keep])
            .output()
            .expect("run php");
        let shown = String::from_utf8_lossy(&out.stdout);
        assert!(shown.contains("end\n"), "{at}, {keep}: {shown}");
        assert_eq!(
            shown.matches("Fatal error: ").count(),
            usize::from(!message.is_empty()),
            "{at}, {keep}: {shown}"
        );
        assert!(shown.contains(message), "{at}, {keep}: {shown}");
        assert_eq!(out.status.code(), Some(status), "{at}, {keep}: {shown}");
    }
}
