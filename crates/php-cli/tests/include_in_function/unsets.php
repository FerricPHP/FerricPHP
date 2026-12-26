<?php
// Takes the including function's variable away, and one of its own.
$tmp = 1;
unset($file, $tmp);
return 'unsets';
