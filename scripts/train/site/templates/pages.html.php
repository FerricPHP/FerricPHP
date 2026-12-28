<ul class="pages">
<?php for ($i = 1; $i <= $last; $i++): ?>
<?php if ($i == $page): ?><li><strong><?= $i ?></strong></li>
<?php elseif ($i === 1 || $i === $last || abs($i - $page) < 3): ?><li><a href="<?= e($request->url(['page' => $i])) ?>"><?= $i ?></a></li>
<?php elseif (abs($i - $page) === 3): ?><li>&hellip;</li>
<?php endif ?>
<?php endfor ?>
</ul>
