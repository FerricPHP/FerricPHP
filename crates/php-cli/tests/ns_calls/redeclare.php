<?php
namespace App\Util;

function Twice() {}
echo "before\n";
if (true) {
    function twice() {}
}
echo "not reached\n";
