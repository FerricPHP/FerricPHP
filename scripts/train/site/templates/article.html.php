<?php $this->extend('layout') ?>
<article id="a<?= $article->id ?>">
<h1><?= e($article->title) ?></h1>
<p><?= e("By {$article->author->name}, {$article->written->format('d.m.Y')}") ?></p>
<?= $body ?>
<p><?= implode(', ', array_map(fn (string $tag): string => '<a href="/articles?tag=' . urlencode($tag) . '">' . e($tag) . '</a>', $article->tags)) ?></p>
</article>
<?php $this->start('head') ?>
<meta name="description" content="<?= e($article->summary(20)) ?>">
<?php $this->stop() ?>
