<?php
namespace Site\One;

// Calls of functions that run without a frame, each guarded by the question
// whether this namespace has a function of the name.
function all($v)
{
    return [
        in_array('1', ['1', 'x'], true),
        in_array($v, ['1', '2']),
        str_contains("v$v", 'v'),
        trim(" $v "),
        strtr("a$v", 'a', 'b'),
        implode('-', [$v, $v]),
        dirname("/x/y$v/z"),
        class_exists('Site\One\None', false),
        property_exists(Holder::class, 'p'),
        // Not frameless: by name, by reference, with defaults, dynamic.
        count([$v]), strlen("n$v"), array_key_exists($v, [1 => 1, 3 => 1]),
        preg_match('/(\d)/', "x$v", $m), $m[1],
        str_replace('a', 'b', 'aa', $n), $n,
        ('strrev')("ab$v"), \call_user_func('strrev', "cd$v"), \array_map('strrev', ["ef$v"]),
    ];
}

function late($v)
{
    return trim(" late $v ");
}

class Holder
{
    public $p;

    public static function ask($v)
    {
        return [in_array($v, [1, 2]), str_starts_with("v$v", 'v'), \trim(" m$v ")];
    }
}
