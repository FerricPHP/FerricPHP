<?php
function second($n) { return "second of b($n)"; }
function between() {}
function first(int|string $n) { static $calls = 10; return "b $n, " . ++$calls; }
