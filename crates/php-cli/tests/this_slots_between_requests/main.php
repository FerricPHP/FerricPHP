<?php
$v = (int) $_GET['v'];
require __DIR__ . '/parent' . ($v & 1 ? 1 : 2) . '.php';
require __DIR__ . '/d.php';
require __DIR__ . '/child' . ($v & 2 ? 2 : 1) . '.php';
foreach ([1, 2] as $round) {
    foreach ([new A, new B, new C, new D, new B, new A] as $o) {
        echo $o::class, ' ', json_encode($o->swap($round)), ' ', json_encode($o->all()), "\n";
    }
}
