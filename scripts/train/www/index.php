<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//
// The request scripts/train/app.sh trains the build's layout on: a small page over
// Doctrine DBAL with an SQLite database in memory, written to touch what application
// code does on every request: autoloading, readonly objects, magic methods, closures,
// output buffering, templates, exceptions, sorting, JSON.
declare(strict_types=1);

require getenv('TRAIN_DBAL') . '/vendor/autoload.php';

use Doctrine\DBAL\Connection;
use Doctrine\DBAL\DriverManager;
use Doctrine\DBAL\ParameterType;
use Doctrine\DBAL\Schema\Schema;

final class Row
{
    public function __construct(
        public readonly int $id,
        public readonly string $name,
        private array $extra = [],
    ) {
    }

    public function __get(string $name): mixed
    {
        return $this->extra[$name] ?? null;
    }

    public function toArray(): array
    {
        return ['id' => $this->id, 'name' => $this->name] + $this->extra;
    }
}

interface Renders
{
    public function render(array $data): string;
}

abstract class View implements Renders
{
    protected static array $made = [];

    public static function make(string $key): static
    {
        return static::$made[static::class . $key] ??= new static();
    }

    protected function e(?string $text): string
    {
        return htmlspecialchars((string) $text, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
    }
}

final class TableView extends View
{
    public function render(array $data): string
    {
        ob_start(); ?>
<table>
<?php foreach ($data['rows'] as $i => $row): ?>
<tr class="<?= $i % 2 ? 'odd' : 'even' ?>"><td><?= $row->id ?></td><td><?= $this->e($row->name) ?></td><td><?= $this->e($row->note ?? '-') ?></td></tr>
<?php endforeach ?>
</table>
<?php
        return ob_get_clean();
    }
}

$db = DriverManager::getConnection(['driver' => 'pdo_sqlite', 'memory' => true]);

$schema = new Schema();
$table = $schema->createTable('item');
$table->addColumn('id', 'integer', ['autoincrement' => true]);
$table->addColumn('name', 'string', ['length' => 80]);
$table->addColumn('note', 'text', ['notnull' => false]);
$table->setPrimaryKey(['id']);
$table->addIndex(['name'], 'item_name');
foreach ($schema->toSql($db->getDatabasePlatform()) as $sql) {
    $db->executeStatement($sql);
}

$db->transactional(function (Connection $db): void {
    for ($i = 0; $i < 25; $i++) {
        $db->insert('item', [
            'name' => ucfirst(str_repeat(chr(97 + $i % 26), 3)) . " <$i>",
            'note' => $i % 3 ? null : json_encode(['n' => $i, 'at' => date('c', 86400 * $i)]),
        ]);
    }
});

$after = max(1, (int) ($_GET['page'] ?? 1));
$query = $db->createQueryBuilder()
    ->select('id', 'name', 'note')
    ->from('item')
    ->where('id > :after')
    ->orderBy('name', 'DESC')
    ->setMaxResults(15)
    ->setParameter('after', $after, ParameterType::INTEGER);
$rows = array_map(
    static fn (array $r): Row => new Row((int) $r['id'], $r['name'], ['note' => $r['note']]),
    $query->executeQuery()->fetchAllAssociative(),
);
usort($rows, fn (Row $a, Row $b): int => strcmp($a->name, $b->name) ?: $a->id <=> $b->id);

$message = '';
try {
    $db->executeQuery('SELECT * FROM nothing');
} catch (\Doctrine\DBAL\Exception $e) {
    $message = preg_replace_callback('/\b(\w+)\b/', fn (array $m): string => strtolower($m[1]), $e->getMessage());
}

if (($_GET['as'] ?? '') === 'json') {
    header('Content-Type: application/json');
    echo json_encode(array_map(fn (Row $r): array => $r->toArray(), $rows), JSON_PRETTY_PRINT);
} else {
    $path = array_filter(explode('/', trim($_SERVER['REQUEST_URI'], '/')));
    echo '<h1>', htmlspecialchars(implode(' / ', $path)), '</h1>',
        TableView::make('table')->render(['rows' => $rows]),
        '<p>', htmlspecialchars($message), ' ',
        sprintf('%05.2f %s', 12.3456, number_format(1234567.891, 2)), '</p>';
}
