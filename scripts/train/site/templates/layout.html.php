<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title><?= $this->title($title ?? 'untitled') ?></title>
<?= $this->block('head', '<meta name="robots" content="noindex">') ?>
</head>
<body<?= attributes(['class' => ['page', $kind ?? null ? "page-$kind" : 'page-plain'], 'data-debug' => $debug ?? false]) ?>>
<?php if (!empty($menu)): ?>
<nav><ul>
<?php foreach ($menu as $item): ?>
<?php if (empty($item['roles']) || in_array($role ?? 'guest', $item['roles'], true)): ?>
<li<?= ($here ?? '') === $item['path'] ? ' class="here"' : '' ?>><a href="<?= e($item['path']) ?>"><?= $this->t($item['label']) ?></a>
<?php if (isset($item['children'])): ?><ul><?php foreach ($item['children'] as $child) { echo '<li>', $this->t($child['label']), '</li>'; } ?></ul><?php endif ?></li>
<?php endif ?>
<?php endforeach ?>
</ul></nav>
<?php endif ?>
<?php foreach ($messages ?? [] as $level => $texts): foreach ($texts as $text): ?>
<p class="message <?= $level ?>"><?= e($text) ?></p>
<?php endforeach; endforeach ?>
<main><?= $this->block('content') ?></main>
<?php if ($this->block('aside') !== ''): ?>
<aside><?= $this->block('aside') ?></aside>
<?php else: ?>
<aside>&nbsp;</aside>
<?php endif ?>
<footer><?= date('Y') ?> <?php printf('%s, %d events', e(PHP_OS_FAMILY), Train\Events::count()) ?></footer>
</body>
</html>
