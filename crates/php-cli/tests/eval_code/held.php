<?php
// A constant array of a class is in the code that uses it from its compile on.
class HasArray { const A = [9, 9]; const S = 'text'; const N = 1; }
eval('function uses_array() { return HasArray::A; }');
debug_zval_dump(HasArray::A);
eval('function uses_more() { return [HasArray::A, HasArray::S, HasArray::N, NotThere::A]; } class UsesArray { function f() { return \\hasarray::A; } }');
debug_zval_dump(HasArray::A, uses_array(), HasArray::S);
debug_zval_dump((new UsesArray)->f());
try { uses_more(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
