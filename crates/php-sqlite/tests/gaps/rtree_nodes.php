<?php // The nodes of an R*Tree table are SQLite's, byte for byte: after splits, deletes, moves and with every kind of column.
require __DIR__ . '/ask.php';
$seed = 7;
$next = function (int $below) use (&$seed): int { $seed = ($seed * 1103515245 + 12345) & 0x7fffffff; return ($seed >> 8) % $below; };
$state = function (PDO $d, string $what): void {
    $all = [];
    foreach (['node' => 'nodeno', 'rowid' => 'rowid', 'parent' => 'nodeno'] as $of => $key) {
        $rows = $d->query("select * from r_$of order by $key")->fetchAll(PDO::FETCH_NUM);
        $all[] = count($rows) . ' ' . md5(serialize($rows));
    }
    echo $what, ': ', implode(', ', $all), ' ', $d->query("select rtreecheck('r')")->fetchColumn(), "\n";
};
foreach (['rtree(id, x0, x1)', 'rtree(id, x0, x1, y0, y1, +a, +b)', 'rtree_i32(id, x0, x1, y0, y1, z0, z1)', 'rtree(id, x0, x1, b0, b1, c0, c1, d0, d1, e0, e1)'] as $module) {
    foreach ([512, 4096] as $page) {
        $d = new PDO('sqlite::memory:');
        $d->exec("pragma page_size = $page");
        $d->exec("create virtual table r using $module");
        echo $module, ' ', $page, ' ', $d->query('select length(data) from r_node')->fetchColumn(), "\n";
        $columns = count($d->query('pragma table_info(r)')->fetchAll());
        $coordinates = $columns - 1 - 2 * substr_count($module, '+');
        $row = function (?int $id) use ($next, $columns, $coordinates): array {
            $row = [$id];
            for ($i = 0; $i < $coordinates; $i += 2) { $at = $next(20000) / 8 - 1000; array_push($row, $at, $at + $next(400) / 8); }
            while (count($row) < $columns) $row[] = 'extra ' . $next(1000);
            return $row;
        };
        $d->beginTransaction();
        $add = $d->prepare('insert or replace into r values(' . implode(', ', array_fill(0, $columns, '?')) . ')');
        for ($i = 0; $i < 700; $i++) $add->execute($row($next(4) ? null : 1 + $next(900)));
        $state($d, 'added');
        $drop = $d->prepare('delete from r where id = ?');
        for ($i = 0; $i < 300; $i++) $drop->execute([1 + $next(900)]);
        $state($d, 'deleted');
        $move = $d->prepare('update or replace r set id = ?, x0 = x0 + ?, x1 = x1 + ? where id = ?');
        for ($i = 0; $i < 150; $i++) { $by = $next(4000) / 8; $move->execute([1 + $next(900), $by, $by + 1, 1 + $next(900)]); }
        $state($d, 'moved');
        $d->exec('update r set x1 = x1 + 1 where x0 > 0');
        $state($d, 'many moved');
        $d->exec('delete from r where x0 < 900');
        $state($d, 'many deleted');
        $d->commit();
        $d->exec('delete from r');
        $state($d, 'empty');
        $add->execute($row(null));
        $state($d, 'one');
    }
}
