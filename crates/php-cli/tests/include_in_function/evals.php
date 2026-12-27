<?php
// No variable of its own: the evaluated code has.
return eval('$seen = basename($file); $file = "evaled"; return $seen;');
