<?php
// An object that says when it goes.
$kept = new class { function __destruct() { echo '[kept destroyed]'; } };
return 'keeps';
