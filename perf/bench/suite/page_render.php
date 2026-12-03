<?php
// Typical web-page rendering: echo into ob_start(), implode(), htmlspecialchars(),
// number_format() in loops of echoes, and building rows (arrays of arrays, interpolation).
$rows = [];
for ($r = 0; $r < 200; $r++) {
    $rows[] = [
        'id' => $r,
        'name' => "User <$r> & \"co\"",
        'plain' => "plain text $r",
        'tags' => ['a', 'b', 'c' . $r],
        'price' => $r * 1234.5678,
    ];
}
$total = 0;
for ($iter = 0; $iter < 300; $iter++) {
    ob_start();
    echo "<table>\n";
    foreach ($rows as $row) {
        echo '<tr><td>', $row['id'], '</td><td>', htmlspecialchars($row['name']), '</td><td>',
            htmlspecialchars($row['plain']), '</td><td>', implode(', ', $row['tags']), '</td><td>',
            number_format($row['price'], 2), "</td></tr>\n";
    }
    echo "</table>\n";
    $total += strlen(ob_get_clean());
    $built = [];
    for ($r = 0; $r < 200; $r++) {
        $built[] = ['id' => $r, 'label' => "row $r of {$iter}", 'cells' => [$r, $r + 1, $r * 2]];
    }
    $total += count($built);
}
echo $total, "\n";
