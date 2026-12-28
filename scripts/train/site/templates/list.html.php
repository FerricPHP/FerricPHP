<?php $this->extend('layout') ?>
<h1><?= e($title) ?></h1>
<dl>
<?php foreach ($rows as $name => $value): ?>
<dt><?= e($name) ?></dt><dd><?= is_array($value) ? '<pre>' . e(print_r($value, true)) . '</pre>' : e(match (true) { is_bool($value) => $value ? 'yes' : 'no', $value === null => '-', is_float($value) => round($value, 3), default => (string) $value }) ?></dd>
<?php endforeach ?>
</dl>
