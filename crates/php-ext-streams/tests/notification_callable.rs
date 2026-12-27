// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `stream_context_get_params()['notification']` is the callable the
//! notifier resolved when it was set, as `zend_get_callable_zval_from_fcc()`
//! gives it back: functions by their declared names, methods as `[class or
//! object, declared name]` (a static one without its object), objects as
//! themselves. Expected output from php8.5 -n.

fn php(code: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn the_notification_callable_comes_back_resolved() {
    let out = php(r#"class Foo {
    static function bar() {}
    function baz() {}
    function __call($n, $a) {}
    private function priv() {}
    function mine() { return stream_context_create([], ['notification' => [$this, 'priv']]); }
}
class Child extends Foo {}
function cb() {}
$show = function ($n) {
    $c = stream_context_create([], ['notification' => $n]);
    $v = stream_context_get_params($c)['notification'];
    if (is_array($v)) {
        echo '[', is_object($v[0]) ? get_class($v[0]) . ' object' : $v[0], ', ', $v[1], "]\n";
    } else {
        echo is_object($v) ? get_class($v) . ' object' : $v, "\n";
    }
};
foreach (['cb', 'CB', 'strlen', 'Foo::bar', 'child::BAR', ['Foo', 'bar'], ['foo', 'BAR'], [new Foo, 'BAZ'], [new Foo, 'bar'], [new Foo, 'Undefined'], fn() => 1, strlen(...)] as $n) {
    $show($n);
}
$v = stream_context_get_params((new Foo)->mine())['notification'];
echo get_class($v[0]), ' object, ', $v[1], "\n";"#);
    assert_eq!(
        out,
        "cb\ncb\nstrlen\n[Foo, bar]\n[Child, bar]\n[Foo, bar]\n[Foo, bar]\n\
         [Foo object, baz]\n[Foo, bar]\n[Foo object, Undefined]\nClosure object\n\
         Closure object\nFoo object, priv\n"
    );
}
