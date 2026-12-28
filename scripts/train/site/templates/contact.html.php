<?php $this->extend('layout') ?>
<form method="post"<?= attributes(['action' => $request->path, 'novalidate' => true, 'class' => null]) ?>>
<input type="hidden" name="token" value="<?= e($token) ?>">
<?php foreach ($fields as $name => ['label' => $label, 'type' => $type]): ?>
<label><?= e($label) ?>
<?php switch ($type):
case 'text': ?>
<textarea name="<?= $name ?>"><?= e($values[$name] ?? '') ?></textarea>
<?php break; case 'choice': ?>
<select name="<?= $name ?>"><?php foreach ($choices as $value => $text): ?><option value="<?= e($value) ?>"<?= ($values[$name] ?? null) == $value ? ' selected' : '' ?>><?= e($text) ?></option><?php endforeach ?></select>
<?php break; default: ?>
<input type="<?= $type ?>" name="<?= $name ?>" value="<?= e($values[$name] ?? '') ?>">
<?php endswitch ?>
</label>
<?php foreach ($errors[$name] ?? [] as $error): ?><span class="error"><?= e($error) ?></span><?php endforeach ?>
<?php endforeach ?>
<button>Send</button>
</form>
