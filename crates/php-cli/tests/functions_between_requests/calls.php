<?php
function calls($n)
{
    $out = [first($n), FIRST($n + 1), guarded($n), second(...)($n)];
    foreach (['sometimes', 'made'] as $which) {
        try {
            $out[] = $which === 'made' ? made($n) : sometimes($n);
        } catch (Error $e) {
            $out[] = get_class($e) . ': ' . $e->getMessage() . ' on line ' . $e->getLine();
        }
    }
    $out[] = strlen(first(first($n))) . ' ' . (function () { return second(second('x')); })();
    return $out;
}
