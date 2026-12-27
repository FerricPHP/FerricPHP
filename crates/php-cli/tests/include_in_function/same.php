<?php
// Uses the name of the including function's own variable.
$seen = $file ?? 'unset';
$file = 'changed by same.php';
return $seen === 'unset' ? 'unset' : basename($seen);
