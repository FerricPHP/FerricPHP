<?php $this->extend('layout') ?>
<h1><?= e($title) ?></h1>
<?php if ($articles): ?>
<table>
<tr><?php foreach (['title', 'author', 'written', 'words'] as $column): ?><th><a href="<?= e($request->url(['sort' => $column])) ?>"><?= ucfirst($column) ?></a></th><?php endforeach ?></tr>
<?php foreach ($articles as $i => $article): ?>
<tr class="<?= $this->cycle('odd', 'even') ?><?= $i === 0 ? ' first' : '' ?>">
<td><a href="<?= e(Train\Route::url('article', ['slug' => $article->slug])) ?>"><?= e($article->title) ?></a><?php if ($article->isNew()): ?> <em>new</em><?php endif ?></td>
<td><?= e($article->author?->name ?? 'nobody') ?></td>
<td><time datetime="<?= $article->written->format(DATE_ATOM) ?>"><?= $article->written->format('j F Y') ?></time></td>
<td><?= number_format($article->words()) ?></td>
</tr>
<?php endforeach ?>
</table>
<?= $this->part('pages', ['page' => $page, 'last' => $last, 'request' => $request]) ?>
<?php else: ?>
<p>No articles.</p>
<?php endif ?>
<?php $this->start('aside') ?>
<ul><?php foreach ($tags as $tag => $count): ?><li><?= e($tag) ?> (<?= $count ?>)</li><?php endforeach ?></ul>
<?php $this->stop() ?>
