<?php
// Which functions the namespace has is the request's: declared by a file
// before the sites run, by `eval`, after a site ran (which then keeps what it
// found until the request ends), under a condition, or not at all.
$v = (int) $_GET['v'];
if ($v === 2 || $v === 5) {
    include __DIR__ . '/other.php';
}
include __DIR__ . '/sites.php';
if ($v === 3) {
    eval('namespace Site\One; function trim($s) { return "evaluated" . \trim($s); } function STR_Contains($a, $b) { return "[$a|$b]"; }');
}
if ($v === 6) {
    eval('namespace Site\Two; function in_array($n, $l) { return "another namespace"; } function trim($s) { return "no"; }');
}
for ($i = 0; $i < 3; $i++) {
    echo "$v.$i ", json_encode(Site\One\all($v), JSON_UNESCAPED_SLASHES), "\n";
    echo json_encode(Site\One\Holder::ask($v)), "\n";
    if ($i === 0 && $v === 4) {
        eval('namespace Site\One; function trim($s) { return "too late"; } function str_starts_with($a, $b) { return "too late"; } function strlen($s) { return "too late"; }');
        echo Site\One\late($v), "\n";
    }
}
echo json_encode([function_exists('site\one\in_array'), function_exists('Site\One\trim')]), "\n";
