<?php
function first($n) { static $calls = 0; return 'a' . $n . '-' . ++$calls; }
function second($n) { return "second of a($n)"; }
