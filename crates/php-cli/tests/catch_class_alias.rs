// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `catch` of a `class_alias()` name catches what its class does: C's
//! `ZEND_CATCH` looks the name up in the class table
//! (`zend_fetch_class_by_name`, no autoloading) and tests the exception
//! with `instanceof_function`. WordPress's tests catch PHPUnit's
//! exceptions by such aliases (`PHPUnit_Framework_AssertionFailedError`).
//! Expected output from `php8.5 -n`.

use std::io::Write;
use std::process::{Command, Stdio};

const SCRIPT: &str = r#"<?php
namespace Foo { class E extends \Exception {} class F extends E {} interface I {} class G extends \Exception implements I {} }
namespace {
function early() { try { throw new Foo\F('early'); } catch (E_Alias $e) { echo "caught ", get_class($e), " by an alias made after this was compiled\n"; } }
class_alias('Foo\E', 'E_Alias');
class_alias('Foo\I', 'I_Alias');
early();
try { throw new Foo\E('x'); } catch (E_Alias $e) { echo "caught its own class\n"; }
try { throw new Foo\G('g'); } catch (E_Alias $e) { echo "wrong\n"; } catch (I_Alias $e) { echo "caught by an interface's alias\n"; }
try { throw new Foo\F('f'); } catch (I_Alias | E_Alias $e) { echo "caught by the second of a union\n"; }
try { throw new Foo\F('f'); } catch (\E_ALIAS $e) { echo "caught in another case\n"; }
try { try { throw new Foo\G('g'); } catch (E_Alias $e) { echo "wrong\n"; } } catch (Exception $e) { echo "passed on: ", $e->getMessage(), "\n"; }
try { try { throw new Exception('plain'); } catch (Not_Declared $e) { echo "wrong\n"; } } catch (Exception $e) { echo "not declared catches nothing: ", $e->getMessage(), "\n"; }
for ($i = 0; $i < 3; $i++) { try { throw new Foo\F("$i"); } catch (E_Alias $e) { echo $e->getMessage(); } }
echo "\n";
}
"#;

const EXPECTED: &str = r#"caught Foo\F by an alias made after this was compiled
caught its own class
caught by an interface's alias
caught by the second of a union
caught in another case
passed on: g
not declared catches nothing: plain
012
"#;

#[test]
fn catch_by_a_class_alias() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("php runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(SCRIPT.as_bytes())
        .expect("write");
    let out = child.wait_with_output().expect("php ends");
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
}
