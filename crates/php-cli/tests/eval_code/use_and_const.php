<?php
// `use` and `const` in eval()'d code: what they warn of, and what they refuse.
set_error_handler(function ($n, $m, $f, $l) { echo "$n $m ", basename($f), ":$l\n"; return true; });
foreach (['use Foo;', 'use \Foo; echo "code\n";', "\n use function strlen;\n use const E_ALL;", 'namespace { use Foo; }',
    'namespace { use A; } namespace B { use C; } namespace { use D; }', 'namespace A; use Foo; echo Foo::class, "\n";',
    'use Foo as Bar; echo Bar::class, "\n";', 'use A\{B, C as D}; echo B::class, D::class, "\n";',
    'use A\B; use function A\B; use const A\B; echo B::class, "\n";',
    'const ONE = 1, LIST_OF = [ONE, E_ALL => PHP_INT_SIZE]; var_dump(LIST_OF[0]);', 'namespace N { const ONE = \ONE + 1; var_dump(ONE); }'] as $code) {
    echo $code, "\n";
    for ($i = 0; $i < 3; $i++) { var_dump(eval($code)); }
}
restore_error_handler();
// Compile errors are fatal: each ends a script of its own.
foreach (['use A\B; use C\B;', "use A\\B;\nuse A\\B;", 'use A\{B, C as b};', 'namespace N; use B as C; use D as C;', 'use A\self;', 'use A\B as int;',
    'use function A\f; use function B\F;', 'use const A\C; use const B\C;', 'const X = 1; use const A\X;', 'use const A\X; const X = 1;',
    '$x = 1; const X = $x;', 'const X = 1, Y = [strlen("a")];', 'const X = new static;', 'const X = new $x;', 'const X = static::class;', 'const X = $f(...);',
    'namespace N { const X = "a$b"; }', 'const null = 1;'] as $code) {
    echo $code, "\n";
    foreach (['', 'eval("return 1;"); '] as $before) {
        $script = $before . 'eval(' . var_export($code, true) . '); echo "not reached\n";';
        echo trim(shell_exec(PHP_BINARY . ' -n -d fatal_error_backtraces=0 -d display_errors=1 -d log_errors=0 -r ' . escapeshellarg($script))), "\n";
    }
}
