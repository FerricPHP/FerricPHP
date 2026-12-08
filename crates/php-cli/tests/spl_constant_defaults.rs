// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Defaults of SPL and Phar methods that the stubs give as constants
//! (`SORT_REGULAR`, `RegexIterator::MATCH`, `A::X | A::Y`): reflection
//! shows the stub's text with `isDefaultValueConstant()` and the constant's
//! name, `getDefaultValue()` its value, and calls that omit or skip the
//! argument (named arguments) get that value.

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `source` (from standard input) with no php.ini (`__DIR__` is the
/// working directory; only its iterator's flags are printed).
fn run(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Expected output: PHP 8.5.
#[test]
fn constant_defaults_of_spl_and_phar_methods() {
    assert_eq!(run(SOURCE), EXPECTED);
}

const SOURCE: &str = r#"<?php
$ms = [['ArrayObject','asort'],['ArrayIterator','ksort'],['RecursiveIteratorIterator','__construct'],['RecursiveTreeIterator','__construct'],['RegexIterator','__construct'],['RecursiveRegexIterator','__construct'],['CachingIterator','__construct'],['RecursiveCachingIterator','__construct'],['MultipleIterator','__construct'],['FilesystemIterator','__construct'],['RecursiveDirectoryIterator','__construct'],['SplFileObject','fseek'],['ArrayObject','count'],['Phar','__construct'],['SplFileInfo','openFile'],['ArrayObject','__construct']];
foreach ($ms as [$c, $m]) {
    foreach ((new ReflectionMethod($c, $m))->getParameters() as $p) {
        echo "$c::$m ", $p;
        if ($p->isDefaultValueAvailable()) { echo ' => ', var_export($p->getDefaultValue(), true), ' const=', var_export($p->isDefaultValueConstant(), true); if ($p->isDefaultValueConstant()) echo ' ', $p->getDefaultValueConstantName(); }
        echo "\n";
    }
}
$a = new ArrayObject(['b' => 2, 'a' => 1, 'c' => 0]); $a->asort(); echo implode(',', array_keys($a->getArrayCopy())), "\n";
$a->ksort(flags: SORT_STRING); echo implode(',', array_keys($a->getArrayCopy())), "\n";
$it = new RecursiveIteratorIterator(new RecursiveArrayIterator([1, [2, 3]]), flags: 0);
foreach ($it as $v) echo $v; echo "\n";
$r = new RegexIterator(new ArrayIterator(['a1', 'b', 'c2']), '/\d/', flags: 0);
echo implode(',', iterator_to_array($r)), "\n";
$c = new CachingIterator(new ArrayIterator([1, 2])); foreach ($c as $v) echo $c->hasNext() ? 'y' : 'n'; echo "\n";
$mi = new MultipleIterator(); echo $mi->getFlags(), "\n";
$fi = new FilesystemIterator(__DIR__); echo $fi->getFlags(), "\n";
$fi = new FilesystemIterator(__DIR__, flags: FilesystemIterator::SKIP_DOTS); echo $fi->getFlags(), "\n";
echo count(new ArrayObject([1, [2]]), mode: COUNT_RECURSIVE), "\n";
"#;

const EXPECTED: &str = r#"ArrayObject::asort Parameter #0 [ <optional> int $flags = SORT_REGULAR ] => 0 const=true SORT_REGULAR
ArrayIterator::ksort Parameter #0 [ <optional> int $flags = SORT_REGULAR ] => 0 const=true SORT_REGULAR
RecursiveIteratorIterator::__construct Parameter #0 [ <required> Traversable $iterator ]
RecursiveIteratorIterator::__construct Parameter #1 [ <optional> int $mode = RecursiveIteratorIterator::LEAVES_ONLY ] => 0 const=true RecursiveIteratorIterator::LEAVES_ONLY
RecursiveIteratorIterator::__construct Parameter #2 [ <optional> int $flags = 0 ] => 0 const=false
RecursiveTreeIterator::__construct Parameter #0 [ <required> RecursiveIterator|IteratorAggregate $iterator ]
RecursiveTreeIterator::__construct Parameter #1 [ <optional> int $flags = RecursiveTreeIterator::BYPASS_KEY ] => 8 const=true RecursiveTreeIterator::BYPASS_KEY
RecursiveTreeIterator::__construct Parameter #2 [ <optional> int $cachingIteratorFlags = CachingIterator::CATCH_GET_CHILD ] => 16 const=true CachingIterator::CATCH_GET_CHILD
RecursiveTreeIterator::__construct Parameter #3 [ <optional> int $mode = RecursiveTreeIterator::SELF_FIRST ] => 1 const=true RecursiveTreeIterator::SELF_FIRST
RegexIterator::__construct Parameter #0 [ <required> Iterator $iterator ]
RegexIterator::__construct Parameter #1 [ <required> string $pattern ]
RegexIterator::__construct Parameter #2 [ <optional> int $mode = RegexIterator::MATCH ] => 0 const=true RegexIterator::MATCH
RegexIterator::__construct Parameter #3 [ <optional> int $flags = 0 ] => 0 const=false
RegexIterator::__construct Parameter #4 [ <optional> int $pregFlags = 0 ] => 0 const=false
RecursiveRegexIterator::__construct Parameter #0 [ <required> RecursiveIterator $iterator ]
RecursiveRegexIterator::__construct Parameter #1 [ <required> string $pattern ]
RecursiveRegexIterator::__construct Parameter #2 [ <optional> int $mode = RecursiveRegexIterator::MATCH ] => 0 const=true RecursiveRegexIterator::MATCH
RecursiveRegexIterator::__construct Parameter #3 [ <optional> int $flags = 0 ] => 0 const=false
RecursiveRegexIterator::__construct Parameter #4 [ <optional> int $pregFlags = 0 ] => 0 const=false
CachingIterator::__construct Parameter #0 [ <required> Iterator $iterator ]
CachingIterator::__construct Parameter #1 [ <optional> int $flags = CachingIterator::CALL_TOSTRING ] => 1 const=true CachingIterator::CALL_TOSTRING
RecursiveCachingIterator::__construct Parameter #0 [ <required> Iterator $iterator ]
RecursiveCachingIterator::__construct Parameter #1 [ <optional> int $flags = RecursiveCachingIterator::CALL_TOSTRING ] => 1 const=true RecursiveCachingIterator::CALL_TOSTRING
MultipleIterator::__construct Parameter #0 [ <optional> int $flags = MultipleIterator::MIT_NEED_ALL | MultipleIterator::MIT_KEYS_NUMERIC ] => 1 const=false
FilesystemIterator::__construct Parameter #0 [ <required> string $directory ]
FilesystemIterator::__construct Parameter #1 [ <optional> int $flags = FilesystemIterator::KEY_AS_PATHNAME | FilesystemIterator::CURRENT_AS_FILEINFO | FilesystemIterator::SKIP_DOTS ] => 4096 const=false
RecursiveDirectoryIterator::__construct Parameter #0 [ <required> string $directory ]
RecursiveDirectoryIterator::__construct Parameter #1 [ <optional> int $flags = FilesystemIterator::KEY_AS_PATHNAME | FilesystemIterator::CURRENT_AS_FILEINFO ] => 0 const=false
SplFileObject::fseek Parameter #0 [ <required> int $offset ]
SplFileObject::fseek Parameter #1 [ <optional> int $whence = SEEK_SET ] => 0 const=true SEEK_SET
Phar::__construct Parameter #0 [ <required> string $filename ]
Phar::__construct Parameter #1 [ <optional> int $flags = FilesystemIterator::SKIP_DOTS | FilesystemIterator::UNIX_PATHS ] => 12288 const=false
Phar::__construct Parameter #2 [ <optional> ?string $alias = null ] => NULL const=false
SplFileInfo::openFile Parameter #0 [ <optional> string $mode = "r" ] => 'r' const=false
SplFileInfo::openFile Parameter #1 [ <optional> bool $useIncludePath = false ] => false const=false
SplFileInfo::openFile Parameter #2 [ <optional> $context = null ] => NULL const=false
ArrayObject::__construct Parameter #0 [ <optional> object|array $array = [] ] => array (
) const=false
ArrayObject::__construct Parameter #1 [ <optional> int $flags = 0 ] => 0 const=false
ArrayObject::__construct Parameter #2 [ <optional> string $iteratorClass = ArrayIterator::class ] => 'ArrayIterator' const=false
c,a,b
a,b,c
123
a1,c2
yn
1
4096
4096
2
"#;

/// A default the stub writes as an integer product: reflection shows the
/// text (`2 * 1024 * 1024`), its value is the product, and it is not a
/// constant. Expected output: PHP 8.5.
#[test]
fn product_default_of_spl_temp_file_object() {
    assert_eq!(
        run(
            r#"<?php $p = (new ReflectionMethod("SplTempFileObject", "__construct"))->getParameters()[0]; echo $p, " ", var_export($p->getDefaultValue(), true), " ", var_export($p->isDefaultValueConstant(), true), "\n";"#
        ),
        "Parameter #0 [ <optional> int $maxMemory = 2 * 1024 * 1024 ] 2097152 false\n"
    );
}
