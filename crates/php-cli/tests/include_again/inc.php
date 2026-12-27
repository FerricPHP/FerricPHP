<?php
// Included several times by main.php: declares once.
if (!function_exists('counted')) {
    function counted() { static $n = 0; return ++$n; }
    function steps() { static $n = 0; while (true) { yield ++$n; } }
    class Counter {
        public int $hooked { get { static $g = 0; return ++$g; } }
        static function sm() { static $k = 0; return ++$k; }
        function m() { static $k = 10; return ++$k; }
    }
    trait Counting { function tm() { static $q = 0; return ++$q; } }
    class WithTrait { use Counting; }
    enum Level { case Low; static function seen() { static $s = 0; return ++$s; } }
}
return [include __DIR__ . '/top.php', function () { static $m = 0; return ++$m; }];
