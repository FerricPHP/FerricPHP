<?php
// Calls the including function once more while it runs.
return isset($depth) && $depth < 3 ? 'd' . $depth . '>' . nest($depth + 1) : 'end';
