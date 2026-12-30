<?php
// An uninitialized (or null) typed property of an object that is used as an
// object or as an array, through `$this`, a variable, a name and a call.
set_error_handler(function ($no, $msg) { echo "[$msg] "; return true; });
class Any { public $x = 7; }
function byref(&$x) { }
const WAYS = [
    '->x =' => '@P->x = 1', '->x .=' => '@P->x .= 1', '->x++' => '@P->x++', '--->x' => '--@P->x', '->x ??=' => '@P->x ??= 1', '->x[] =' => '@P->x[] = 1', '->x[1][2] =' => '@P->x[1][2] = 1', '->x->y =' => '@P->x->y = 1',
    '& ->x' => '$r = &@P->x', '->x = &' => '$v = 1; @P->x = &$v', 'argument ->x' => 'byref(@P->x)', 'argument ->x of a name' => '$f = "byref"; $f(@P->x)', 'foreach ->x &' => 'foreach (@P->x as &$v);', 'list ->x' => '[@P->x] = [1]', 'unset ->x' => 'unset(@P->x)', 'unset ->x[1]' => 'unset(@P->x[1])', 'isset ->x' => 'var_dump(isset(@P->x))',
    '->{$n} =' => '$n = "x"; @P->{$n} = 1', '[] =' => '@P[] = 1', '[1] =' => '@P[1] = 1', '[1] .=' => '@P[1] .= 1', '[1]->x =' => '@P[1]->x = 1', '[][] =' => '@P[][1] = 1', '& []' => '$r = &@P[]', '& it' => '$r = &@P', 'argument' => 'byref(@P)', 'unset [1]' => 'unset(@P[1])', 'foreach &' => 'foreach (@P as &$v);', '+=' => '@P += 1', '++' => '@P++', '??=' => '@P ??= null',
];
$n = 0;
foreach (['int $P', '?int $P', '?int $P = null', 'array $P', '?array $P = null', 'mixed $P', '?Any $P', '?Any $P = null', 'false|int $P = false', 'readonly int $P', 'private(set) ?Any $P', '$P'] as $prop) {
    $prop = preg_match('/^(readonly|private)/', $prop) ? "public $prop" : ($prop == '$P' ? 'public $P' : "public $prop");
    foreach (WAYS as $way => $code) {
        $c = 'C' . ++$n;
        $own = str_replace('@P', '$this->P', $code); $var = str_replace('@P', '$o->P', $code); $name = str_replace('@P', '$o->{$p}', $code); $call = str_replace('@P', 'g($o)->P', $code);
        eval("class $c { $prop; function f() { $own; } } function v$n(\$o) { $var; } function n$n(\$o) { \$p = 'P'; $name; } function c$n(\$o) { $call; }");
        echo substr($prop, 7), ", $way: ";
        $last = null;
        foreach ([fn($o) => $o->f(), "v$n", "n$n", "c$n"] as $k => $f) {
            $o = new $c; ob_start();
            // (Twice: at the second time the site knows the property.)
            foreach ([1, 2] as $_) {
                try { $f($o); } catch (Error $e) { echo $e::class, ': ', $e->getMessage(), '; '; }
                echo substr(preg_replace('/\s+/', ' ', print_r($o, true)), strlen("$c Object "), 60), ' ';
            }
            $now = ob_get_clean();
            if ($now !== $last) echo $k ? "\n    " . ['', 'variable', 'name', 'call'][$k] . ': ' : '', $now;
            $last = $now;
        }
        echo "\n";
    }
}
function g($o) { return $o; }
echo "\nunset since, with and without __get()\n";
class G { public ?Any $p; public ?int $i = 1; function __get($n) { echo "get $n "; return $n === 'p' ? new Any : null; } }
class H { public ?Any $p; public ?int $i = 1; }
foreach (['G', 'H'] as $c) {
    foreach ([function ($o) { $o->p->x = 1; }, function ($o) { $o->i->x = 1; }, function ($o) { $o->p->x[] = 1; }, function ($o) { $o->i[] = 1; }] as $f) {
        foreach ([false, true] as $unset) { $o = new $c; if ($unset) { unset($o->p, $o->i); } try { $f($o); } catch (Error $e) { echo $e->getMessage(), ' '; } echo json_encode(array_keys(get_object_vars($o))), "\n"; }
    }
}
echo "\nlazy\n";
class Z { public ?Any $p; public int $i; }
$o = (new ReflectionClass('Z'))->newLazyGhost(function ($o) { echo 'init '; $o->i = 1; });
try { $o->p->x = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; } try { $o->i->x = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; } var_dump($o);
