// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A declaration's constant expressions fold as C's `zend_eval_const_expr`
//! does: a class constant (`zend_try_ct_eval_class_const`: the class's own,
//! declared above and where its scope is known, or a public one of a class
//! in `CG(class_table)`, one bound early earlier in the file included, but
//! none of them while opcache compiles), comparisons, `&&`/`||`, `??`, `?:`,
//! offsets and casts. A property default that folds to a value its type
//! refuses is then a compile error, and a `static` initializer that does
//! not fold is null until the function runs. A user constant defined before
//! the file is compiled folds too, in declarations and bodies
//! (`zend_try_ct_eval_const`, `can_ct_eval_const`), unless it is deprecated
//! or opcache compiles the file (`ZEND_COMPILE_NO_CONSTANT_SUBSTITUTION`).
//! A fetch in a function or method body folds the same way, arrays
//! included (another class's once its declaration has compiled or from a
//! file run before): each literal is one more holder of the constant's
//! array, which `debug_zval_dump` shows, and an integer constant whose type
//! takes only floats is a float there too. Opcache interns every string
//! of an array it keeps, short ones too.
//! An error raised while a bare constant is resolved (`ZEND_AST_CONSTANT`,
//! which sets no `EG(filename_override)`) is reported at the executing op,
//! not at the declaration.
//! Expected output from `php8.5 -n` (`%DIR%` the scripts' directory).

use std::process::Command;

struct Case {
    name: &'static str,
    files: &'static [(&'static str, &'static str)],
    opts: &'static [&'static str],
    expected: &'static str,
}

const CASES: &[Case] = &[
    Case {
        name: r#"c01"#,
        files: &[(
            r#"c01.php"#,
            r#"<?php
class D { const C = "5"; public int $x = self::C; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/c01.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c02"#,
        files: &[(
            r#"c02.php"#,
            r#"<?php
class A { const X = "5"; }
class B { public int $x = A::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/c02.php on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c03"#,
        files: &[(
            r#"c03.php"#,
            r#"<?php
class P { const X = "5"; }
class A extends P { const Y = "6"; }
class B { public int $x = A::Y; public int $z = 1; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/c03.php on line 4
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c04"#,
        files: &[(
            r#"c04.php"#,
            r#"<?php
class P { const X = "5"; }
class A extends P { }
class B { public int $x = A::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/c04.php on line 4
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c05"#,
        files: &[(
            r#"c05.php"#,
            r#"<?php
class B { public string $x = ReflectionMethod::IS_PUBLIC; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use int as default value for property B::$x of type string in %DIR%/c05.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c06"#,
        files: &[(
            r#"c06.php"#,
            r#"<?php
class X { const A = 1; const string B = self::A; }
echo "compiled\n"; try { echo X::B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use int as value for class constant X::B of type string in %DIR%/c06.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c07"#,
        files: &[(
            r#"c07.php"#,
            r#"<?php
enum E: string { const V = 1; case A = self::V; }
echo "compiled\n"; try { var_dump(E::A); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
TypeError: Enum case type int does not match enum backing type string
"#,
    },
    Case {
        name: r#"c08"#,
        files: &[(
            r#"c08.php"#,
            r#"<?php
class D { #[\Deprecated] const C = "5"; public int $x = self::C; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled

Deprecated: Constant D::C is deprecated in %DIR%/c08.php on line 2
Cannot assign string to property D::$x of type int
"#,
    },
    Case {
        name: r#"c09"#,
        files: &[(
            r#"c09.php"#,
            r#"<?php
trait T { const C = "x"; public int $p = self::C; }
class U { use T; }
echo "compiled\n"; try { new U; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property U::$p of type int
"#,
    },
    Case {
        name: r#"c10"#,
        files: &[(
            r#"c10.php"#,
            r#"<?php
$f = function () { class D { const C = "5"; public int $x = self::C; } };
$f();
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property D::$x of type int
"#,
    },
    Case {
        name: r#"c11"#,
        files: &[(
            r#"c11.php"#,
            r#"<?php
class D { const C = "5"; public static int $s = self::C; }
echo "compiled\n"; try { echo D::$s; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$s of type int in %DIR%/c11.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c12"#,
        files: &[(
            r#"c12.php"#,
            r#"<?php
class D { const A = [1, [2]]; public int $x = self::A; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign array to property D::$x of type int
"#,
    },
    Case {
        name: r#"c13"#,
        files: &[(
            r#"c13.php"#,
            r#"<?php
class D { public int $x = self::C; const C = "5"; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property D::$x of type int
"#,
    },
    Case {
        name: r#"c14"#,
        files: &[(
            r#"c14.php"#,
            r#"<?php
class D { const C = "5"; public int $x = D::C; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/c14.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c15"#,
        files: &[(
            r#"c15.php"#,
            r#"<?php
class D { const C = "5"; const E = self::C . "1"; public int $x = self::E; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/c15.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c16"#,
        files: &[(
            r#"c16.php"#,
            r#"<?php
class D { private const C = "5"; protected const P = "6"; public int $x = self::C; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/c16.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c17"#,
        files: &[(
            r#"c17.php"#,
            r#"<?php
interface I { const C = "5"; }
class D implements I { public int $x = self::C; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property D::$x of type int
"#,
    },
    Case {
        name: r#"c18"#,
        files: &[(
            r#"c18.php"#,
            r#"<?php
class A { const X = "5"; }
function f() { class B { public int $x = A::X; } }
f();
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/c18.php on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c19"#,
        files: &[(
            r#"c19.php"#,
            r#"<?php
class A implements Countable { const X = "5"; function count(): int { return 0; } }
class B { public int $x = A::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"c20"#,
        files: &[(
            r#"c20.php"#,
            r#"<?php
class A { const X = 5; const Y = self::X * 2; }
class B { public string $x = A::Y; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use int as default value for property B::$x of type string in %DIR%/c20.php on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c21"#,
        files: &[(
            r#"c21.php"#,
            r#"<?php
class D { const C = "5"; public function f(int $a = self::C) { return $a; } }
echo "compiled\n"; try { echo (new D)->f(), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$p = (new ReflectionMethod('D', 'f'))->getParameters()[0]; var_dump($p->isDefaultValueConstant());
"#,
        )],
        opts: &[],
        expected: r#"compiled
5
bool(true)
"#,
    },
    Case {
        name: r#"c22"#,
        files: &[(
            r#"c22.php"#,
            r#"<?php
class A { const X = "5"; }
const G = A::X;
class B { public int $x = G; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"c23"#,
        files: &[(
            r#"c23.php"#,
            r#"<?php
#[Attribute] class At { function __construct(public int $v) {} }
class D { const C = "5"; #[At(self::C)] public $x; }
echo "compiled\n"; try { var_dump((new ReflectionProperty('D', 'x'))->getAttributes()[0]->newInstance()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
object(At)#1 (1) {
  ["v"]=>
  int(5)
}
"#,
    },
    Case {
        name: r#"c24"#,
        files: &[(
            r#"c24.php"#,
            r#"<?php
class D { const A = [1, "x" => 2.5]; public int $x = self::A; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use array as default value for property D::$x of type int in %DIR%/c24.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c25a"#,
        files: &[
            (
                r#"c25a.php"#,
                r#"<?php
class A implements Countable { const X = "5"; const Y = [1, 2]; function count(): int { return 0; } }
include __DIR__ . '/c25b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"c25b.inc"#,
                r#"<?php
class B { public int $x = A::X; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/c25b.inc on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c26"#,
        files: &[(
            r#"c26.php"#,
            r#"<?php
if (true) { class A { const X = "5"; } }
class B { public int $x = A::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"c27"#,
        files: &[(
            r#"c27.php"#,
            r#"<?php
$o = new class { const C = "5"; public int $x = self::C; };
echo "compiled\n";
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property class@anonymous::$x of type int in %DIR%/c27.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c28"#,
        files: &[(
            r#"c28.php"#,
            r#"<?php
class A { const X = "5"; }
class B { public int $x = B::Y; const Y = A::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"c29"#,
        files: &[(
            r#"c29.php"#,
            r#"<?php
class P { const X = "5"; }
class A extends P { public int $x = parent::X; }
echo "compiled\n"; try { new A; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property A::$x of type int
"#,
    },
    Case {
        name: r#"c30"#,
        files: &[(
            r#"c30.php"#,
            r#"<?php
namespace N;
class A { const X = "5"; }
class B { public int $x = A::X; public int $y = \N\A::X; }
echo "compiled\n"; try { new B; } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property N\B::$x of type int in %DIR%/c30.php on line 4
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c31"#,
        files: &[(
            r#"c31.php"#,
            r#"<?php
class A { const X = "5"; }
class B { public ?int $x = A::X ?? 1; public int $y = A::X + 1; public int|string $z = A::X; }
echo "compiled\n"; $b = new B; var_dump($b);
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type ?int in %DIR%/c31.php on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c32"#,
        files: &[(
            r#"c32.php"#,
            r#"<?php
class A { protected const X = "5"; }
class B extends A { public int $x = A::X; }
echo "compiled\n"; try { new B; } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"c33"#,
        files: &[(
            r#"c33.php"#,
            r#"<?php
class A { private const X = "5"; }
class B { public int $x = A::X; }
echo "compiled\n"; try { new B; } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot access private constant A::X
"#,
    },
    Case {
        name: r#"c34"#,
        files: &[(
            r#"c34.php"#,
            r#"<?php
class D { const C = 1.5; public int $x = self::C; }
echo "compiled\n";
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use float as default value for property D::$x of type int in %DIR%/c34.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d01"#,
        files: &[(
            r#"d01.php"#,
            r#"<?php
class D { public int $x = 1 < 2; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use true as default value for property D::$x of type int in %DIR%/d01.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d02"#,
        files: &[(
            r#"d02.php"#,
            r#"<?php
class D { public int $x = "5" ?? 1; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d02.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d03"#,
        files: &[(
            r#"d03.php"#,
            r#"<?php
class D { public int $x = true ? "5" : 1; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d03.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d04"#,
        files: &[(
            r#"d04.php"#,
            r#"<?php
class D { public int $x = 1 && 0; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use false as default value for property D::$x of type int in %DIR%/d04.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d05"#,
        files: &[(
            r#"d05.php"#,
            r#"<?php
class D { public int $x = [1, "a"][1]; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d05.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d06"#,
        files: &[(
            r#"d06.php"#,
            r#"<?php
class D { public int $x = "abc"[1]; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d06.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d07"#,
        files: &[(
            r#"d07.php"#,
            r#"<?php
class D { public int $x = 1 <=> 2; public string $y = 1 === 1; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use true as default value for property D::$y of type string in %DIR%/d07.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d08"#,
        files: &[(
            r#"d08.php"#,
            r#"<?php
class D { public int $x = null ?? "s"; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d08.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d09"#,
        files: &[(
            r#"d09.php"#,
            r#"<?php
class D { public int $x = 0 ?: "s"; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d09.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d10"#,
        files: &[(
            r#"d10.php"#,
            r#"<?php
class D { public int $x = 1 > 2; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use false as default value for property D::$x of type int in %DIR%/d10.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d11"#,
        files: &[(
            r#"d11.php"#,
            r#"<?php
class D { const A = ["k" => "v"]; public int $x = self::A["k"]; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d11.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d12"#,
        files: &[(
            r#"d12.php"#,
            r#"<?php
class D { public int $x = false || "a"; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use true as default value for property D::$x of type int in %DIR%/d12.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d13"#,
        files: &[(
            r#"d13.php"#,
            r#"<?php
class D { public int $x = 1.5 . ""; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/d13.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"d14"#,
        files: &[(
            r#"d14.php"#,
            r#"<?php
class D { public int $x = !1; public int $y = ~"a"; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use false as default value for property D::$x of type int in %DIR%/d14.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e01"#,
        files: &[(
            r#"e01.php"#,
            r#"<?php
class A { const float F = 1; }
class B { public $x = A::F; }
var_dump((new B)->x);
"#,
        )],
        opts: &[],
        expected: r#"float(1)
"#,
    },
    Case {
        name: r#"e02"#,
        files: &[(
            r#"e02.php"#,
            r#"<?php
class D { const float F = 1; public $x = self::F; }
var_dump((new D)->x);
"#,
        )],
        opts: &[],
        expected: r#"float(1)
"#,
    },
    Case {
        name: r#"e03"#,
        files: &[(
            r#"e03.php"#,
            r#"<?php
interface I { const X = "5"; }
class B { public int $x = I::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/e03.php on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e04"#,
        files: &[(
            r#"e04.php"#,
            r#"<?php
class A { const X = "5"; }
class B { public int $x = A::{'X'}; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/e04.php on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e05"#,
        files: &[(
            r#"e05.php"#,
            r#"<?php
class D { public int $x = [1] + [2]; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use array as default value for property D::$x of type int in %DIR%/e05.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e06"#,
        files: &[(
            r#"e06.php"#,
            r#"<?php
class D { public int $x = (string) 5; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/e06.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e06b"#,
        files: &[(
            r#"e06b.php"#,
            r#"<?php
class D { public string $x = (int) "5"; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use int as default value for property D::$x of type string in %DIR%/e06b.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e06c"#,
        files: &[(
            r#"e06c.php"#,
            r#"<?php
class D { public $a = (bool) "0"; public $b = (array) 5; public $c = (float) "1.5"; public $d = (array) null; public $e = (int) 1.9; public $f = (string) 1.5; }
var_dump(new D);
"#,
        )],
        opts: &[],
        expected: r#"object(D)#1 (6) {
  ["a"]=>
  bool(false)
  ["b"]=>
  array(1) {
    [0]=>
    int(5)
  }
  ["c"]=>
  float(1.5)
  ["d"]=>
  array(0) {
  }
  ["e"]=>
  int(1)
  ["f"]=>
  string(3) "1.5"
}
"#,
    },
    Case {
        name: r#"e07"#,
        files: &[
            (
                r#"e07.php"#,
                r#"<?php
class P { const X = "5"; }
include __DIR__ . '/e07b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"e07b.inc"#,
                r#"<?php
class A extends P { }
class B { public int $x = A::X; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/e07b.inc on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e08"#,
        files: &[(
            r#"e08.php"#,
            r#"<?php
class A { const X = "a"; }
class B { public int $x = A::X . "b"; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/e08.php on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e09"#,
        files: &[(
            r#"e09.php"#,
            r#"<?php
class D { const C = 5; function f() { return function () { static $x = self::C, $y = D::C; }; } }
var_dump((new ReflectionFunction((new D)->f()))->getStaticVariables());
"#,
        )],
        opts: &[],
        expected: r#"array(2) {
  ["x"]=>
  NULL
  ["y"]=>
  int(5)
}
"#,
    },
    Case {
        name: r#"e10"#,
        files: &[(
            r#"e10.php"#,
            r#"<?php
class A { const X = 7; }
function f() { static $a = A::X, $b = 1 + 2, $c = PHP_INT_SIZE, $d = __FUNCTION__, $e = FOO, $g = A::X > 5 ? "big" : "small"; }
define('FOO', 1);
var_dump((new ReflectionFunction('f'))->getStaticVariables());
f();
var_dump((new ReflectionFunction('f'))->getStaticVariables());
"#,
        )],
        opts: &[],
        expected: r#"array(6) {
  ["a"]=>
  int(7)
  ["b"]=>
  int(3)
  ["c"]=>
  int(8)
  ["d"]=>
  string(1) "f"
  ["e"]=>
  NULL
  ["g"]=>
  string(3) "big"
}
array(6) {
  ["a"]=>
  int(7)
  ["b"]=>
  int(3)
  ["c"]=>
  int(8)
  ["d"]=>
  string(1) "f"
  ["e"]=>
  int(1)
  ["g"]=>
  string(3) "big"
}
"#,
    },
    Case {
        name: r#"e13"#,
        files: &[(
            r#"e13.php"#,
            r#"<?php
class D { const A = [1, 2]; public int $x = self::A[1] ?? 0; public string $y = self::A[5] ?? 3; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign int to property D::$y of type string
"#,
    },
    Case {
        name: r#"e14"#,
        files: &[(
            r#"e14.php"#,
            r#"<?php
class D { public int $x = "abc"["1"]; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/e14.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"e15"#,
        files: &[(
            r#"e15.php"#,
            r#"<?php
class P { const X = "5"; private const Y = "6"; protected const Z = "7"; }
class A extends P { }
class B { public $x = A::X; public $y = A::Y; }
echo "compiled\n"; try { var_dump(new B); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Undefined constant A::Y
"#,
    },
    Case {
        name: r#"e16"#,
        files: &[(
            r#"e16.php"#,
            r#"<?php
class D {
    const A = 1, B = self::A + 1;
    public $x = self::B * 10, $y = self::A <=> self::B, $z = self::A && 0, $w = self::A ?: "no", $v = ~self::A, $u = -self::B, $t = !self::A;
    #[Deprecated] const DEP = 3;
}
var_dump(new D);
"#,
        )],
        opts: &[],
        expected: r#"object(D)#1 (7) {
  ["x"]=>
  int(20)
  ["y"]=>
  int(-1)
  ["z"]=>
  bool(false)
  ["w"]=>
  int(1)
  ["v"]=>
  int(-2)
  ["u"]=>
  int(-2)
  ["t"]=>
  bool(false)
}
"#,
    },
    Case {
        name: r#"s01"#,
        files: &[(
            r#"s01.php"#,
            r#"<?php
class A { const X = 7; }
class D { const C = 5; function f() { static $x = self::C, $y = A::X, $z = self::L; } const L = 9; }
var_dump((new ReflectionMethod('D', 'f'))->getStaticVariables());
"#,
        )],
        opts: &[],
        expected: r#"array(3) {
  ["x"]=>
  int(5)
  ["y"]=>
  int(7)
  ["z"]=>
  NULL
}
"#,
    },
    Case {
        name: r#"u01"#,
        files: &[
            (
                r#"u01.php"#,
                r#"<?php
define('FOO', "5");
include __DIR__ . '/u01b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u01b.inc"#,
                r#"<?php
class B { public int $x = FOO; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/u01b.inc on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u02"#,
        files: &[
            (
                r#"u02.php"#,
                r#"<?php
const BAR = "5";
include __DIR__ . '/u02b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u02b.inc"#,
                r#"<?php
class B { public int $x = BAR; public string $y = BAR . "1"; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/u02b.inc on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u03"#,
        files: &[(
            r#"u03.php"#,
            r#"<?php
define('FOO', "5");
class B { public int $x = FOO; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"u04"#,
        files: &[
            (
                r#"u04.php"#,
                r#"<?php
define('FOO', 1);
include __DIR__ . '/u04b.inc';
var_dump((new ReflectionFunction('g'))->getStaticVariables());
define('FOO2', 2);
g();
var_dump((new ReflectionFunction('g'))->getStaticVariables());
"#,
            ),
            (
                r#"u04b.inc"#,
                r#"<?php
function g() { static $a = FOO, $b = FOO2, $c = FOO + 1; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"array(3) {
  ["a"]=>
  int(1)
  ["b"]=>
  NULL
  ["c"]=>
  int(2)
}
array(3) {
  ["a"]=>
  int(1)
  ["b"]=>
  int(2)
  ["c"]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"u05"#,
        files: &[
            (
                r#"u05.php"#,
                r#"<?php
define('FOO', "5");
include __DIR__ . '/u05b.inc';
echo "compiled\n"; try { new N\B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { new N\C; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u05b.inc"#,
                r#"<?php
namespace N;
class B { public int $x = FOO; }
class C { public int $x = \FOO; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property N\C::$x of type int in %DIR%/u05b.inc on line 4
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u06"#,
        files: &[
            (
                r#"u06.php"#,
                r#"<?php
define('ARR', [1]);
include __DIR__ . '/u06b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u06b.inc"#,
                r#"<?php
class B { public int $x = ARR; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use array as default value for property B::$x of type int in %DIR%/u06b.inc on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u09"#,
        files: &[(
            r#"u09.php"#,
            r#"<?php
define('FOO', "5");
eval('class B { public int $x = FOO; }');
echo "compiled\n";
"#,
        )],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property B::$x of type int in %DIR%/u09.php(3) : eval()'d code on line 1
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u10"#,
        files: &[
            (
                r#"u10.php"#,
                r#"<?php
define('FOO', 7);
include __DIR__ . '/u10b.inc';
include __DIR__ . '/u10b.inc';
"#,
            ),
            (
                r#"u10b.inc"#,
                r#"<?php
$f = function () { static $a = FOO, $b = LATER; };
var_dump((new ReflectionFunction($f))->getStaticVariables());
if (!defined('LATER')) define('LATER', 8);
"#,
            ),
        ],
        opts: &[],
        expected: r#"array(2) {
  ["a"]=>
  int(7)
  ["b"]=>
  NULL
}
array(2) {
  ["a"]=>
  int(7)
  ["b"]=>
  int(8)
}
"#,
    },
    Case {
        name: r#"u11"#,
        files: &[
            (
                r#"u11.php"#,
                r#"<?php
define('N\FOO', "5");
include __DIR__ . '/u11b.inc';
echo "compiled\n"; try { new N\B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u11b.inc"#,
                r#"<?php
namespace N;
class B { public int $x = FOO; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"compiled
Cannot assign string to property N\B::$x of type int
"#,
    },
    Case {
        name: r#"u12"#,
        files: &[
            (
                r#"u12.php"#,
                r#"<?php
define('N\FOO', "5");
include __DIR__ . '/u12b.inc';
echo "compiled\n"; try { new n\B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u12b.inc"#,
                r#"<?php
namespace n;
class B { public int $x = FOO; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as default value for property n\B::$x of type int in %DIR%/u12b.inc on line 3
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u13"#,
        files: &[
            (
                r#"u13.php"#,
                r#"<?php
define('FOO', "5");
include __DIR__ . '/u13b.inc';
echo "compiled\n"; var_dump(B::X);
"#,
            ),
            (
                r#"u13b.inc"#,
                r#"<?php
class B { const int X = FOO; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use string as value for class constant B::X of type int in %DIR%/u13b.inc on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u14"#,
        files: &[
            (
                r#"u14.php"#,
                r#"<?php
define('FOO', "5");
include __DIR__ . '/u14b.inc';
$p = new ReflectionParameter('f', 0);
var_dump($p->isDefaultValueConstant(), $p->getDefaultValueConstantName());
try { f(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u14b.inc"#,
                r#"<?php
function f(int $x = FOO) { var_dump($x); }
"#,
            ),
        ],
        opts: &[],
        expected: r#"bool(true)
string(3) "FOO"
int(5)
"#,
    },
    Case {
        name: r#"u15"#,
        files: &[
            (
                r#"u15.php"#,
                r#"<?php
define('ARR', [[1]]);
define('S', str_repeat('a', 3));
include __DIR__ . '/u15b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u15b.inc"#,
                r#"<?php
class B { public int $x = ARR; }
debug_zval_dump(S);
"#,
            ),
        ],
        opts: &[],
        expected: r#"string(3) "aaa" interned
compiled
Cannot assign array to property B::$x of type int
"#,
    },
    Case {
        name: r#"u16"#,
        files: &[
            (
                r#"u16.php"#,
                r#"<?php
define('S', str_repeat('a', 3));
define('A', [1, 'x' => 2]);
include __DIR__ . '/u16b.inc';
"#,
            ),
            (
                r#"u16b.inc"#,
                r#"<?php
debug_zval_dump(S);
debug_zval_dump(A);
var_dump(defined('S'));
function h() { return S; }
debug_zval_dump(h());
"#,
            ),
        ],
        opts: &[],
        expected: r#"string(3) "aaa" interned
array(2) refcount(3){
  [0]=>
  int(1)
  ["x"]=>
  int(2)
}
bool(true)
string(3) "aaa" interned
"#,
    },
    Case {
        name: r#"u17"#,
        files: &[
            (
                r#"u17.php"#,
                r#"<?php
define('FOO', 3);
include __DIR__ . '/u17b.inc';
echo "compiled\n";
"#,
            ),
            (
                r#"u17b.inc"#,
                r#"<?php
class B { public string $s = FOO > 2 ? FOO : "x"; public array $a = [FOO, FOO * 2]; }
var_dump(new B);
"#,
            ),
        ],
        opts: &[],
        expected: r#"
Fatal error: Cannot use int as default value for property B::$s of type string in %DIR%/u17b.inc on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"u18"#,
        files: &[
            (
                r#"u18.php"#,
                r#"<?php
define('X', 5);
include __DIR__ . '/u18b.inc';
m(fn() => [] * X);
"#,
            ),
            (
                r#"u18b.inc"#,
                r#"<?php
function m($f) { try { $f(); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
m(fn() => [] * X);
m(fn() => [] * LATER);
m(fn() => [] * \X);
define('LATER', 1);
"#,
            ),
        ],
        opts: &[],
        expected: r#"Unsupported operand types: array * int
Undefined constant "LATER"
Unsupported operand types: array * int
Unsupported operand types: int * array
"#,
    },
    Case {
        name: r#"u19"#,
        files: &[
            (
                r#"u19.php"#,
                r#"<?php
const B1 = ['x' => 1];
define('B2', B1);
$k = 'x'; define('B3', [$k => 1]);
define('B4', ['x' => 1, 'yy' => 2]);
define('B5', ['xy' => 1]);
include __DIR__ . '/u19b.inc';
"#,
            ),
            (
                r#"u19b.inc"#,
                r#"<?php
debug_zval_dump(B1);
debug_zval_dump(B2);
debug_zval_dump(B3);
debug_zval_dump(B4);
debug_zval_dump(B5);
"#,
            ),
        ],
        opts: &[],
        expected: r#"array(1) refcount(4){
  ["x"]=>
  int(1)
}
array(1) refcount(3){
  ["x"]=>
  int(1)
}
array(1) refcount(3){
  ["x"]=>
  int(1)
}
array(2) refcount(3){
  ["x"]=>
  int(1)
  ["yy"]=>
  int(2)
}
array(1) refcount(3){
  ["xy"]=>
  int(1)
}
"#,
    },
    Case {
        name: r#"l01"#,
        files: &[
            (
                r#"l01.php"#,
                r#"<?php
include __DIR__ . '/l01b.inc';
try { echo B::X; } catch (Error $e) { echo $e->getMessage(), " @", basename($e->getFile()), ":", $e->getLine(), "\n"; }
echo B::Y, "\n";
try { new B; } catch (Error $e) { echo $e->getMessage(), " @", basename($e->getFile()), ":", $e->getLine(), "\n"; }
try { echo B::$s, "\n"; } catch (Error $e) { echo $e->getMessage(), " @", basename($e->getFile()), ":", $e->getLine(), "\n"; }
echo g(), "\n";
"#,
            ),
            (
                r#"l01b.inc"#,
                r#"<?php
#[\Deprecated] const DEP = "5";
class B {
    const X = UNDEF;
    const Y = DEP;
    public $p = UNDEF2;
    public static $s = DEP;
}
function g($a = DEP) { return $a; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"Undefined constant "UNDEF" @l01.php:3

Deprecated: Constant DEP is deprecated in %DIR%/l01.php on line 4
5
Undefined constant "UNDEF" @l01.php:5
Undefined constant "UNDEF" @l01.php:6

Deprecated: Constant DEP is deprecated in %DIR%/l01b.inc on line 9
5
"#,
    },
    Case {
        name: r#"l02"#,
        files: &[(
            r#"l02.php"#,
            r#"<?php
#[\Deprecated] const DEP = "5";
class C { public $x = DEP; }
echo "compiled\n";
new C;
function f() {
    static $s = DEP;
    return $s;
}
f();
class D { const Z = NOPE; }
function h() {
    return D::Z;
}
try { h(); } catch (Error $e) { echo $e->getMessage(), " @", $e->getLine(), "\n"; }
"#,
        )],
        opts: &[],
        expected: r#"compiled

Deprecated: Constant DEP is deprecated in %DIR%/l02.php on line 5

Deprecated: Constant DEP is deprecated in %DIR%/l02.php on line 7
Undefined constant "NOPE" @13
"#,
    },
    Case {
        name: r#"u08"#,
        files: &[
            (
                r#"u08.php"#,
                r#"<?php
#[\Deprecated] const DEP = "5";
include __DIR__ . '/u08b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u08b.inc"#,
                r#"<?php
class B { public int $x = DEP; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"compiled

Deprecated: Constant DEP is deprecated in %DIR%/u08.php on line 4
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"h00"#,
        files: &[(
            r#"h00.php"#,
            r#"<?php
class D { const A = [1, 2]; const B = self::A; const S = "x" . "y"; }
debug_zval_dump(D::A);
debug_zval_dump(D::B);
function f() { return D::A; }
debug_zval_dump(f());
class E {
    const A = [3, 4];
    function m() { return self::A; }
    function n() { return static::A; }
    function o() { return E::A; }
    static function p() { debug_zval_dump(self::A); }
}
$e = new E;
debug_zval_dump($e->m());
debug_zval_dump($e->n());
debug_zval_dump($e->o());
E::p();
$x = D::A;
debug_zval_dump($x);
debug_zval_dump(PHP_VERSION_ID > 0 ? D::A : []);
"#,
        )],
        opts: &[],
        expected: r#"array(2) packed refcount(8){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed refcount(8){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed refcount(8){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed refcount(5){
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed refcount(5){
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed refcount(5){
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed refcount(5){
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed refcount(9){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed refcount(9){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h01"#,
        files: &[(
            r#"h01.php"#,
            r#"<?php
// own class: self::, by name, declared above / below, typed float, private
class T {
    const float F = 1;
    const A = [1, 2];
    private const P = [5];
    function f() { return self::F; }
    function a() { return self::A; }
    function b() { return T::A; }
    function p() { return self::P; }
    function late() { return self::L; }
    function st() { return static::A; }
    const L = [7, 8];
}
$t = new T;
var_dump($t->f());
debug_zval_dump($t->a());
debug_zval_dump($t->p());
debug_zval_dump($t->late());
debug_zval_dump($t->st());
"#,
        )],
        opts: &[],
        expected: r#"float(1)
array(2) packed refcount(4){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(1) packed refcount(3){
  [0]=>
  int(5)
}
array(2) packed refcount(2){
  [0]=>
  int(7)
  [1]=>
  int(8)
}
array(2) packed refcount(4){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h02"#,
        files: &[(
            r#"h02.php"#,
            r#"<?php
// another class of the file: bound before, after, extends, not bound (interface)
class A { const X = ['a' => 1]; protected const PR = [2]; }
function f() { return A::X; }
debug_zval_dump(f());
function g() { return B::Y; }
class B extends A { const Y = [3]; }
debug_zval_dump(g());
function h() { return B::Y; }
debug_zval_dump(h());
function i() { return B::X; }
debug_zval_dump(i());
interface I { const Z = [4]; }
function j() { return I::Z; }
debug_zval_dump(j());
class C implements I {}
function k() { return C::Z; }
debug_zval_dump(k());
"#,
        )],
        opts: &[],
        expected: r#"array(1) refcount(4){
  ["a"]=>
  int(1)
}
array(1) packed refcount(3){
  [0]=>
  int(3)
}
array(1) packed refcount(3){
  [0]=>
  int(3)
}
array(1) refcount(4){
  ["a"]=>
  int(1)
}
array(1) packed refcount(3){
  [0]=>
  int(4)
}
array(1) packed refcount(3){
  [0]=>
  int(4)
}
"#,
    },
    Case {
        name: r#"h03"#,
        files: &[
            (
                r#"h03.php"#,
                r#"<?php
// a class from an earlier file, before and after its constant is read
include __DIR__ . '/h03b.inc';
eval('function e1() { return Q::V; }');
debug_zval_dump(e1());
debug_zval_dump(Q::V);
eval('function e2() { return Q::V; }');
debug_zval_dump(e2());
file_put_contents(__DIR__ . '/h03c.inc', '<?php function e3() { return Q::V; }');
include __DIR__ . '/h03c.inc';
debug_zval_dump(e3());
"#,
            ),
            (
                r#"h03b.inc"#,
                r#"<?php
class Q { const V = [9, 9]; const S = "str"; }
"#,
            ),
        ],
        opts: &[],
        expected: r#"array(2) packed refcount(3){
  [0]=>
  int(9)
  [1]=>
  int(9)
}
array(2) packed refcount(3){
  [0]=>
  int(9)
  [1]=>
  int(9)
}
array(2) packed refcount(4){
  [0]=>
  int(9)
  [1]=>
  int(9)
}
array(2) packed refcount(5){
  [0]=>
  int(9)
  [1]=>
  int(9)
}
"#,
    },
    Case {
        name: r#"h04"#,
        files: &[(
            r#"h04.php"#,
            r#"<?php
// bigger than 50, nested, deprecated, static var, closures
class D {
    const BIG = [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51];
    const NEST = [[1]];
    #[\Deprecated] const DEP = [1];
    const OK = [1, 2];
    function big() { return self::BIG; }
    function nest() { return self::NEST; }
    function dep() { return @self::DEP; }
    function sv() { static $s = self::OK; return $s; }
    function cl() { return (function () { return self::OK; })(); }
    function cl2() { return (fn () => D::OK)(); }
}
$d = new D;
debug_zval_dump($d->big()[0]);
debug_zval_dump(count($d->big()));
$x = $d->big(); debug_zval_dump($x);
debug_zval_dump($d->nest());
debug_zval_dump($d->dep());
debug_zval_dump($d->sv());
debug_zval_dump($d->cl());
debug_zval_dump($d->cl2());
"#,
        )],
        opts: &[],
        expected: r#"int(1)
int(51)
array(51) packed refcount(3){
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
  [6]=>
  int(7)
  [7]=>
  int(8)
  [8]=>
  int(9)
  [9]=>
  int(10)
  [10]=>
  int(11)
  [11]=>
  int(12)
  [12]=>
  int(13)
  [13]=>
  int(14)
  [14]=>
  int(15)
  [15]=>
  int(16)
  [16]=>
  int(17)
  [17]=>
  int(18)
  [18]=>
  int(19)
  [19]=>
  int(20)
  [20]=>
  int(21)
  [21]=>
  int(22)
  [22]=>
  int(23)
  [23]=>
  int(24)
  [24]=>
  int(25)
  [25]=>
  int(26)
  [26]=>
  int(27)
  [27]=>
  int(28)
  [28]=>
  int(29)
  [29]=>
  int(30)
  [30]=>
  int(31)
  [31]=>
  int(32)
  [32]=>
  int(33)
  [33]=>
  int(34)
  [34]=>
  int(35)
  [35]=>
  int(36)
  [36]=>
  int(37)
  [37]=>
  int(38)
  [38]=>
  int(39)
  [39]=>
  int(40)
  [40]=>
  int(41)
  [41]=>
  int(42)
  [42]=>
  int(43)
  [43]=>
  int(44)
  [44]=>
  int(45)
  [45]=>
  int(46)
  [46]=>
  int(47)
  [47]=>
  int(48)
  [48]=>
  int(49)
  [49]=>
  int(50)
  [50]=>
  int(51)
}
array(1) packed refcount(2){
  [0]=>
  array(1) packed refcount(1){
    [0]=>
    int(1)
  }
}
array(1) packed refcount(2){
  [0]=>
  int(1)
}
array(2) packed refcount(5){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed refcount(5){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed refcount(5){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h05"#,
        files: &[(
            r#"h05.php"#,
            r#"<?php
class D {
    const A = ['abc', 'key' => 'def', 'x' => 'g', 5 => 1.5];
    function a() { return self::A; }
    const B = self::A;
}
function f() { return D::A; }
debug_zval_dump(D::A);
debug_zval_dump((new D)->a());
debug_zval_dump(D::B);
"#,
        )],
        opts: &[],
        expected: r#"array(4) refcount(7){
  [0]=>
  string(3) "abc" refcount(1)
  ["key"]=>
  string(3) "def" refcount(1)
  ["x"]=>
  string(1) "g" interned
  [5]=>
  float(1.5)
}
array(4) refcount(7){
  [0]=>
  string(3) "abc" refcount(1)
  ["key"]=>
  string(3) "def" refcount(1)
  ["x"]=>
  string(1) "g" interned
  [5]=>
  float(1.5)
}
array(4) refcount(7){
  [0]=>
  string(3) "abc" refcount(1)
  ["key"]=>
  string(3) "def" refcount(1)
  ["x"]=>
  string(1) "g" interned
  [5]=>
  float(1.5)
}
"#,
    },
    Case {
        name: r#"h06"#,
        files: &[(
            r#"h06.php"#,
            r#"<?php
// static, enum, interface constant inherited, trait, a class declared in a branch
interface I { const L = [1, 2]; }
enum E: int { const C = [3]; case A = 1; function c() { return self::C; } }
trait T { const TC = [4]; function tc() { return self::TC; } }
class U { use T; }
if (true) { class W { const V = [5]; function v() { return self::V; } } }
function w() { return W::V; }
debug_zval_dump(E::A->c());
debug_zval_dump((new U)->tc());
debug_zval_dump((new W)->v());
debug_zval_dump(w());
debug_zval_dump(I::L);
"#,
        )],
        opts: &[],
        expected: r#"array(1) packed refcount(3){
  [0]=>
  int(3)
}
array(1) packed refcount(3){
  [0]=>
  int(4)
}
array(1) packed refcount(3){
  [0]=>
  int(5)
}
array(1) packed refcount(3){
  [0]=>
  int(5)
}
array(2) packed refcount(3){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h07"#,
        files: &[(
            r#"h07.php"#,
            r#"<?php
// a constant built from other constants, folded in a body
class A { const X = [1, 2]; const S = 'abc'; }
class B extends A {
    const Y = A::X;
    const Z = self::S . 'def';
    const P = parent::X;
    function y() { return self::Y; }
    function z() { return self::Z; }
    function p() { return B::P; }
}
debug_zval_dump(A::X);
debug_zval_dump((new B)->y());
var_dump((new B)->z());
debug_zval_dump((new B)->p());
"#,
        )],
        opts: &[],
        expected: r#"array(2) packed refcount(5){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed refcount(6){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
string(6) "abcdef"
array(2) packed refcount(6){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h08"#,
        files: &[(
            r#"h08.php"#,
            r#"<?php
$a = ['abc', 'k' => 'def'];
debug_zval_dump($a);
class D { const A = ['abc', 'k' => 'def']; const B = 'xyz'; static $s = ['abc']; public $p = ['abc']; }
debug_zval_dump(D::A);
debug_zval_dump(D::B);
debug_zval_dump(D::$s);
debug_zval_dump((new D)->p);
function f() { return D::A; }
debug_zval_dump(f());
"#,
        )],
        opts: &[],
        expected: r#"array(2) refcount(3){
  [0]=>
  string(3) "abc" refcount(1)
  ["k"]=>
  string(3) "def" refcount(1)
}
array(2) refcount(4){
  [0]=>
  string(3) "abc" refcount(1)
  ["k"]=>
  string(3) "def" refcount(1)
}
string(3) "xyz" interned
array(1) packed refcount(3){
  [0]=>
  string(3) "abc" refcount(1)
}
array(1) packed refcount(2){
  [0]=>
  string(3) "abc" refcount(1)
}
array(2) refcount(4){
  [0]=>
  string(3) "abc" refcount(1)
  ["k"]=>
  string(3) "def" refcount(1)
}
"#,
    },
    Case {
        name: r#"c01_opcache"#,
        files: &[(
            r#"c01.php"#,
            r#"<?php
class D { const C = "5"; public int $x = self::C; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/c01.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c02_opcache"#,
        files: &[(
            r#"c02.php"#,
            r#"<?php
class A { const X = "5"; }
class B { public int $x = A::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"c05_opcache"#,
        files: &[(
            r#"c05.php"#,
            r#"<?php
class B { public string $x = ReflectionMethod::IS_PUBLIC; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign int to property B::$x of type string
"#,
    },
    Case {
        name: r#"c06_opcache"#,
        files: &[(
            r#"c06.php"#,
            r#"<?php
class X { const A = 1; const string B = self::A; }
echo "compiled\n"; try { echo X::B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"
Fatal error: Cannot use int as value for class constant X::B of type string in %DIR%/c06.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c11_opcache"#,
        files: &[(
            r#"c11.php"#,
            r#"<?php
class D { const C = "5"; public static int $s = self::C; }
echo "compiled\n"; try { echo D::$s; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$s of type int in %DIR%/c11.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c14_opcache"#,
        files: &[(
            r#"c14.php"#,
            r#"<?php
class D { const C = "5"; public int $x = D::C; }
echo "compiled\n"; try { new D; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"
Fatal error: Cannot use string as default value for property D::$x of type int in %DIR%/c14.php on line 2
Stack trace:
#0 {main}
"#,
    },
    Case {
        name: r#"c18_opcache"#,
        files: &[(
            r#"c18.php"#,
            r#"<?php
class A { const X = "5"; }
function f() { class B { public int $x = A::X; } }
f();
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"c20_opcache"#,
        files: &[(
            r#"c20.php"#,
            r#"<?php
class A { const X = 5; const Y = self::X * 2; }
class B { public string $x = A::Y; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign int to property B::$x of type string
"#,
    },
    Case {
        name: r#"c25a_opcache"#,
        files: &[
            (
                r#"c25a.php"#,
                r#"<?php
class A implements Countable { const X = "5"; const Y = [1, 2]; function count(): int { return 0; } }
include __DIR__ . '/c25b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"c25b.inc"#,
                r#"<?php
class B { public int $x = A::X; }
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"e03_opcache"#,
        files: &[(
            r#"e03.php"#,
            r#"<?php
interface I { const X = "5"; }
class B { public int $x = I::X; }
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"e07_opcache"#,
        files: &[
            (
                r#"e07.php"#,
                r#"<?php
class P { const X = "5"; }
include __DIR__ . '/e07b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"e07b.inc"#,
                r#"<?php
class A extends P { }
class B { public int $x = A::X; }
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"e10_opcache"#,
        files: &[(
            r#"e10.php"#,
            r#"<?php
class A { const X = 7; }
function f() { static $a = A::X, $b = 1 + 2, $c = PHP_INT_SIZE, $d = __FUNCTION__, $e = FOO, $g = A::X > 5 ? "big" : "small"; }
define('FOO', 1);
var_dump((new ReflectionFunction('f'))->getStaticVariables());
f();
var_dump((new ReflectionFunction('f'))->getStaticVariables());
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(6) {
  ["a"]=>
  NULL
  ["b"]=>
  int(3)
  ["c"]=>
  int(8)
  ["d"]=>
  string(1) "f"
  ["e"]=>
  NULL
  ["g"]=>
  NULL
}
array(6) {
  ["a"]=>
  int(7)
  ["b"]=>
  int(3)
  ["c"]=>
  int(8)
  ["d"]=>
  string(1) "f"
  ["e"]=>
  int(1)
  ["g"]=>
  string(3) "big"
}
"#,
    },
    Case {
        name: r#"s01_opcache"#,
        files: &[(
            r#"s01.php"#,
            r#"<?php
class A { const X = 7; }
class D { const C = 5; function f() { static $x = self::C, $y = A::X, $z = self::L; } const L = 9; }
var_dump((new ReflectionMethod('D', 'f'))->getStaticVariables());
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(3) {
  ["x"]=>
  int(5)
  ["y"]=>
  NULL
  ["z"]=>
  NULL
}
"#,
    },
    Case {
        name: r#"u01_opcache"#,
        files: &[
            (
                r#"u01.php"#,
                r#"<?php
define('FOO', "5");
include __DIR__ . '/u01b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u01b.inc"#,
                r#"<?php
class B { public int $x = FOO; }
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"u02_opcache"#,
        files: &[
            (
                r#"u02.php"#,
                r#"<?php
const BAR = "5";
include __DIR__ . '/u02b.inc';
echo "compiled\n"; try { new B; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            ),
            (
                r#"u02b.inc"#,
                r#"<?php
class B { public int $x = BAR; public string $y = BAR . "1"; }
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled
Cannot assign string to property B::$x of type int
"#,
    },
    Case {
        name: r#"u04_opcache"#,
        files: &[
            (
                r#"u04.php"#,
                r#"<?php
define('FOO', 1);
include __DIR__ . '/u04b.inc';
var_dump((new ReflectionFunction('g'))->getStaticVariables());
define('FOO2', 2);
g();
var_dump((new ReflectionFunction('g'))->getStaticVariables());
"#,
            ),
            (
                r#"u04b.inc"#,
                r#"<?php
function g() { static $a = FOO, $b = FOO2, $c = FOO + 1; }
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(3) {
  ["a"]=>
  NULL
  ["b"]=>
  NULL
  ["c"]=>
  NULL
}
array(3) {
  ["a"]=>
  int(1)
  ["b"]=>
  int(2)
  ["c"]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"u10_opcache"#,
        files: &[
            (
                r#"u10.php"#,
                r#"<?php
define('FOO', 7);
include __DIR__ . '/u10b.inc';
include __DIR__ . '/u10b.inc';
"#,
            ),
            (
                r#"u10b.inc"#,
                r#"<?php
$f = function () { static $a = FOO, $b = LATER; };
var_dump((new ReflectionFunction($f))->getStaticVariables());
if (!defined('LATER')) define('LATER', 8);
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(2) {
  ["a"]=>
  NULL
  ["b"]=>
  NULL
}
array(2) {
  ["a"]=>
  NULL
  ["b"]=>
  NULL
}
"#,
    },
    Case {
        name: r#"u13_opcache"#,
        files: &[
            (
                r#"u13.php"#,
                r#"<?php
define('FOO', "5");
include __DIR__ . '/u13b.inc';
echo "compiled\n"; var_dump(B::X);
"#,
            ),
            (
                r#"u13b.inc"#,
                r#"<?php
class B { const int X = FOO; }
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"compiled

Fatal error: Uncaught TypeError: Cannot assign string to class constant B::X of type int in %DIR%/u13.php:4
Stack trace:
#0 {main}
  thrown in %DIR%/u13.php on line 4
"#,
    },
    Case {
        name: r#"u18_opcache"#,
        files: &[
            (
                r#"u18.php"#,
                r#"<?php
define('X', 5);
include __DIR__ . '/u18b.inc';
m(fn() => [] * X);
"#,
            ),
            (
                r#"u18b.inc"#,
                r#"<?php
function m($f) { try { $f(); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
m(fn() => [] * X);
m(fn() => [] * LATER);
m(fn() => [] * \X);
define('LATER', 1);
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"Unsupported operand types: int * array
Undefined constant "LATER"
Unsupported operand types: int * array
Unsupported operand types: int * array
"#,
    },
    Case {
        name: r#"h00_opcache"#,
        files: &[(
            r#"h00.php"#,
            r#"<?php
class D { const A = [1, 2]; const B = self::A; const S = "x" . "y"; }
debug_zval_dump(D::A);
debug_zval_dump(D::B);
function f() { return D::A; }
debug_zval_dump(f());
class E {
    const A = [3, 4];
    function m() { return self::A; }
    function n() { return static::A; }
    function o() { return E::A; }
    static function p() { debug_zval_dump(self::A); }
}
$e = new E;
debug_zval_dump($e->m());
debug_zval_dump($e->n());
debug_zval_dump($e->o());
E::p();
$x = D::A;
debug_zval_dump($x);
debug_zval_dump(PHP_VERSION_ID > 0 ? D::A : []);
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed interned {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed interned {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed interned {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed interned {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h01_opcache"#,
        files: &[(
            r#"h01.php"#,
            r#"<?php
// own class: self::, by name, declared above / below, typed float, private
class T {
    const float F = 1;
    const A = [1, 2];
    private const P = [5];
    function f() { return self::F; }
    function a() { return self::A; }
    function b() { return T::A; }
    function p() { return self::P; }
    function late() { return self::L; }
    function st() { return static::A; }
    const L = [7, 8];
}
$t = new T;
var_dump($t->f());
debug_zval_dump($t->a());
debug_zval_dump($t->p());
debug_zval_dump($t->late());
debug_zval_dump($t->st());
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"float(1)
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(1) packed interned {
  [0]=>
  int(5)
}
array(2) packed interned {
  [0]=>
  int(7)
  [1]=>
  int(8)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h02_opcache"#,
        files: &[(
            r#"h02.php"#,
            r#"<?php
// another class of the file: bound before, after, extends, not bound (interface)
class A { const X = ['a' => 1]; protected const PR = [2]; }
function f() { return A::X; }
debug_zval_dump(f());
function g() { return B::Y; }
class B extends A { const Y = [3]; }
debug_zval_dump(g());
function h() { return B::Y; }
debug_zval_dump(h());
function i() { return B::X; }
debug_zval_dump(i());
interface I { const Z = [4]; }
function j() { return I::Z; }
debug_zval_dump(j());
class C implements I {}
function k() { return C::Z; }
debug_zval_dump(k());
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(1) interned {
  ["a"]=>
  int(1)
}
array(1) packed interned {
  [0]=>
  int(3)
}
array(1) packed interned {
  [0]=>
  int(3)
}
array(1) interned {
  ["a"]=>
  int(1)
}
array(1) packed interned {
  [0]=>
  int(4)
}
array(1) packed interned {
  [0]=>
  int(4)
}
"#,
    },
    Case {
        name: r#"h03_opcache"#,
        files: &[
            (
                r#"h03.php"#,
                r#"<?php
// a class from an earlier file, before and after its constant is read
include __DIR__ . '/h03b.inc';
eval('function e1() { return Q::V; }');
debug_zval_dump(e1());
debug_zval_dump(Q::V);
eval('function e2() { return Q::V; }');
debug_zval_dump(e2());
file_put_contents(__DIR__ . '/h03c.inc', '<?php function e3() { return Q::V; }');
include __DIR__ . '/h03c.inc';
debug_zval_dump(e3());
"#,
            ),
            (
                r#"h03b.inc"#,
                r#"<?php
class Q { const V = [9, 9]; const S = "str"; }
"#,
            ),
        ],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(2) packed interned {
  [0]=>
  int(9)
  [1]=>
  int(9)
}
array(2) packed interned {
  [0]=>
  int(9)
  [1]=>
  int(9)
}
array(2) packed interned {
  [0]=>
  int(9)
  [1]=>
  int(9)
}
array(2) packed interned {
  [0]=>
  int(9)
  [1]=>
  int(9)
}
"#,
    },
    Case {
        name: r#"h04_opcache"#,
        files: &[(
            r#"h04.php"#,
            r#"<?php
// bigger than 50, nested, deprecated, static var, closures
class D {
    const BIG = [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51];
    const NEST = [[1]];
    #[\Deprecated] const DEP = [1];
    const OK = [1, 2];
    function big() { return self::BIG; }
    function nest() { return self::NEST; }
    function dep() { return @self::DEP; }
    function sv() { static $s = self::OK; return $s; }
    function cl() { return (function () { return self::OK; })(); }
    function cl2() { return (fn () => D::OK)(); }
}
$d = new D;
debug_zval_dump($d->big()[0]);
debug_zval_dump(count($d->big()));
$x = $d->big(); debug_zval_dump($x);
debug_zval_dump($d->nest());
debug_zval_dump($d->dep());
debug_zval_dump($d->sv());
debug_zval_dump($d->cl());
debug_zval_dump($d->cl2());
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"int(1)
int(51)
array(51) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
  [6]=>
  int(7)
  [7]=>
  int(8)
  [8]=>
  int(9)
  [9]=>
  int(10)
  [10]=>
  int(11)
  [11]=>
  int(12)
  [12]=>
  int(13)
  [13]=>
  int(14)
  [14]=>
  int(15)
  [15]=>
  int(16)
  [16]=>
  int(17)
  [17]=>
  int(18)
  [18]=>
  int(19)
  [19]=>
  int(20)
  [20]=>
  int(21)
  [21]=>
  int(22)
  [22]=>
  int(23)
  [23]=>
  int(24)
  [24]=>
  int(25)
  [25]=>
  int(26)
  [26]=>
  int(27)
  [27]=>
  int(28)
  [28]=>
  int(29)
  [29]=>
  int(30)
  [30]=>
  int(31)
  [31]=>
  int(32)
  [32]=>
  int(33)
  [33]=>
  int(34)
  [34]=>
  int(35)
  [35]=>
  int(36)
  [36]=>
  int(37)
  [37]=>
  int(38)
  [38]=>
  int(39)
  [39]=>
  int(40)
  [40]=>
  int(41)
  [41]=>
  int(42)
  [42]=>
  int(43)
  [43]=>
  int(44)
  [44]=>
  int(45)
  [45]=>
  int(46)
  [46]=>
  int(47)
  [47]=>
  int(48)
  [48]=>
  int(49)
  [49]=>
  int(50)
  [50]=>
  int(51)
}
array(1) packed interned {
  [0]=>
  array(1) packed interned {
    [0]=>
    int(1)
  }
}
array(1) packed interned {
  [0]=>
  int(1)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h05_opcache"#,
        files: &[(
            r#"h05.php"#,
            r#"<?php
class D {
    const A = ['abc', 'key' => 'def', 'x' => 'g', 5 => 1.5];
    function a() { return self::A; }
    const B = self::A;
}
function f() { return D::A; }
debug_zval_dump(D::A);
debug_zval_dump((new D)->a());
debug_zval_dump(D::B);
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(4) interned {
  [0]=>
  string(3) "abc" interned
  ["key"]=>
  string(3) "def" interned
  ["x"]=>
  string(1) "g" interned
  [5]=>
  float(1.5)
}
array(4) interned {
  [0]=>
  string(3) "abc" interned
  ["key"]=>
  string(3) "def" interned
  ["x"]=>
  string(1) "g" interned
  [5]=>
  float(1.5)
}
array(4) interned {
  [0]=>
  string(3) "abc" interned
  ["key"]=>
  string(3) "def" interned
  ["x"]=>
  string(1) "g" interned
  [5]=>
  float(1.5)
}
"#,
    },
    Case {
        name: r#"h06_opcache"#,
        files: &[(
            r#"h06.php"#,
            r#"<?php
// static, enum, interface constant inherited, trait, a class declared in a branch
interface I { const L = [1, 2]; }
enum E: int { const C = [3]; case A = 1; function c() { return self::C; } }
trait T { const TC = [4]; function tc() { return self::TC; } }
class U { use T; }
if (true) { class W { const V = [5]; function v() { return self::V; } } }
function w() { return W::V; }
debug_zval_dump(E::A->c());
debug_zval_dump((new U)->tc());
debug_zval_dump((new W)->v());
debug_zval_dump(w());
debug_zval_dump(I::L);
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(1) packed interned {
  [0]=>
  int(3)
}
array(1) packed interned {
  [0]=>
  int(4)
}
array(1) packed interned {
  [0]=>
  int(5)
}
array(1) packed interned {
  [0]=>
  int(5)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h07_opcache"#,
        files: &[(
            r#"h07.php"#,
            r#"<?php
// a constant built from other constants, folded in a body
class A { const X = [1, 2]; const S = 'abc'; }
class B extends A {
    const Y = A::X;
    const Z = self::S . 'def';
    const P = parent::X;
    function y() { return self::Y; }
    function z() { return self::Z; }
    function p() { return B::P; }
}
debug_zval_dump(A::X);
debug_zval_dump((new B)->y());
var_dump((new B)->z());
debug_zval_dump((new B)->p());
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
string(6) "abcdef"
array(2) packed interned {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    },
    Case {
        name: r#"h08_opcache"#,
        files: &[(
            r#"h08.php"#,
            r#"<?php
$a = ['abc', 'k' => 'def'];
debug_zval_dump($a);
class D { const A = ['abc', 'k' => 'def']; const B = 'xyz'; static $s = ['abc']; public $p = ['abc']; }
debug_zval_dump(D::A);
debug_zval_dump(D::B);
debug_zval_dump(D::$s);
debug_zval_dump((new D)->p);
function f() { return D::A; }
debug_zval_dump(f());
"#,
        )],
        opts: &[
            r#"-d"#,
            r#"opcache.enable=1"#,
            r#"-d"#,
            r#"opcache.enable_cli=1"#,
            r#"-d"#,
            r#"opcache.file_update_protection=0"#,
        ],
        expected: r#"array(2) interned {
  [0]=>
  string(3) "abc" interned
  ["k"]=>
  string(3) "def" interned
}
array(2) interned {
  [0]=>
  string(3) "abc" interned
  ["k"]=>
  string(3) "def" interned
}
string(3) "xyz" interned
array(1) packed interned {
  [0]=>
  string(3) "abc" interned
}
array(1) packed interned {
  [0]=>
  string(3) "abc" interned
}
array(2) interned {
  [0]=>
  string(3) "abc" interned
  ["k"]=>
  string(3) "def" interned
}
"#,
    },
];

#[test]
fn constant_expressions_fold_as_c() {
    let mut failures = Vec::new();
    for case in CASES {
        let dir =
            std::env::temp_dir().join(format!("ct-fold-{}-{}", std::process::id(), case.name));
        std::fs::create_dir_all(&dir).expect("mkdir");
        for (name, src) in case.files {
            std::fs::write(dir.join(name), src).expect("write");
        }
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .arg("-n")
            .args(case.opts)
            .arg(dir.join(case.files[0].0))
            .current_dir(&dir)
            .output()
            .expect("php runs");
        let mut got = String::from_utf8_lossy(&out.stdout).into_owned();
        got.push_str(&String::from_utf8_lossy(&out.stderr));
        let got = got.replace(&dir.display().to_string(), "%DIR%");
        let _ = std::fs::remove_dir_all(&dir);
        if got != case.expected {
            failures.push(format!(
                "{}:\n--- expected\n{}--- got\n{}",
                case.name, case.expected, got
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
