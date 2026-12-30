<?php
// realpath(), stat() and the other functions of a file's name, called
// directly, by name, with values to convert, and where they warn or throw.
$dir = sys_get_temp_dir() . '/candidate_26_' . getmypid();
mkdir($dir);
$dir = realpath($dir);
$f = "$dir/file.txt";
file_put_contents($f, 'twelve bytes');
touch($f, 1000000000, 1100000000);
chmod($f, 0640);
mkdir("$dir/sub");
symlink($f, "$dir/link");
symlink("$dir/none", "$dir/broken");
register_shutdown_function(function () use ($dir) {
  // (`open_basedir` is set by then.)
  exec('cd ' . escapeshellarg($dir) . ' && rm -f link broken file.txt new && rmdir sub && cd .. && rmdir ' . escapeshellarg($dir));
});
function show($v) {
  global $dir;
  if (is_array($v)) {
    $k = implode(',', array_keys($v));
    $same = array_slice($v, 0, 13) === array_values(array_slice($v, 13));
    $v = $k . ' same=' . var_export($same, true) . sprintf(' mode=%o size=%d mtime=%d atime=%d', $v['mode'], $v['size'], $v['mtime'], $v['atime']);
    // The permissions, the size and the times of a directory or a link are the system's.
    if (!str_contains($v, 'mode=100')) $v = preg_replace('/(?<=mode=)(4|12).*/', '$1', $v);
  }
  return str_replace($dir, '<dir>', is_string($v) ? $v : var_export($v, true));
}
set_error_handler(function ($no, $msg) use ($dir) { echo '  [', str_replace($dir, '<dir>', $msg), "]\n"; return true; });

chdir($dir);
$paths = ['file' => $f, 'dir' => "$dir/sub", 'link' => "$dir/link", 'broken' => "$dir/broken", 'missing' => "$dir/none",
  'dots' => "$dir/sub/../file.txt", 'slashes' => "$dir//sub//", 'under a file' => "$f/x", 'file/' => "$f/", 'relative' => 'file.txt',
  'relative dots' => './sub/../link', 'empty' => '', 'dot' => '.', 'url' => "file://$f", 'no wrapper' => 'nosuch://x', 'data' => 'data:,abc'];
foreach ($paths as $what => $p) {
  echo "== $what\n";
  for ($i = 0; $i < 2; $i++) {
    // (The second time from the stat and realpath caches.)
    $r = [];
    $r[] = realpath($p);
    $r[] = file_exists($p);
    $r[] = is_file($p);
    $r[] = is_dir($p);
    $r[] = is_link($p);
    $r[] = is_readable($p);
    $r[] = is_writable($p);
    $r[] = is_writeable($p);
    if (!is_dir($p)) $r[] = filesize($p);
    if (!is_dir($p)) $r[] = filemtime($p);
    echo implode(' ', array_map('show', $r)), "\n";
    echo show(stat($p)), "\n";
    echo show(lstat($p)), "\n";
  }
}

echo "== by name\n";
foreach (['realpath', 'file_exists', 'is_file', 'filesize', 'stat'] as $fn) echo show($fn($f)), ' ', show(call_user_func($fn, $f)), "\n";
echo show(array_map('realpath', [$f, "$dir/none"])[0]), "\n";

echo "== values\n";
class P { function __toString() { echo '(to string)'; return $GLOBALS['f']; } }
$o = new P;
var_dump(show(realpath($o)), is_file($o), stat($o)['size'], file_exists(null), realpath(5), is_dir(1.5), is_file(true));
$ref = &$f; var_dump(is_file($ref), show(realpath($ref)));
foreach ([fn() => realpath("a\0b"),
  fn() => realpath([]), fn() => stat(new stdClass), fn() => is_dir(), fn() => realpath($f, 1), fn() => realpath(path: $f), fn() => is_file(...[$f])] as $c) {
  try { echo show($c()), "\n"; } catch (Error $e) { echo $e::class, ': ', $e->getMessage(), "\n"; }
}

echo "== the stat cache\n";
var_dump(filesize($f)); 
shell_exec('printf 123 > ' . escapeshellarg($f));
var_dump(filesize($f), stat($f)['size']); clearstatcache(); var_dump(filesize($f), stat($f)['size']);
file_put_contents($f, 'by PHP'); var_dump(filesize($f));
$s = stat($f); $t = stat($f); $s['size'] = -1; $s[] = 'more'; var_dump($t['size'], count($t), array_key_last($s));
var_dump(file_exists("$dir/new")); touch("$dir/new"); var_dump(file_exists("$dir/new"), show(realpath("$dir/new"))); unlink("$dir/new"); var_dump(file_exists("$dir/new"), realpath("$dir/new"));

echo "== a wrapper\n";
class W {
  public $context;
  function url_stat($path, $flags) { echo "(url_stat $path $flags)"; return str_ends_with($path, 'no') ? false : ['size' => 7, 'mode' => 0100644, 'mtime' => 5]; }
}
stream_wrapper_register('wr', 'W');
var_dump(file_exists('wr://yes'), file_exists('wr://no'), is_file('wr://yes'), filesize('wr://yes'), stat('wr://yes')['size'], lstat('wr://no'), realpath('wr://yes'), is_file($f));
stream_wrapper_unregister('file'); stream_wrapper_register('file', 'W');
var_dump(is_file('/any/no'), stat('/any/thing')['size'], file_exists('/any/thing'), show(realpath($f)));
stream_wrapper_restore('file');
var_dump(is_file('/any/thing'), is_file($f));

echo "== open_basedir\n";
ini_set('open_basedir', "$dir/sub");
clearstatcache();
var_dump(file_exists($f), is_file($f), stat($f), lstat($f), filesize($f), realpath($f), is_dir("$dir/sub"), show(realpath("$dir/sub")));
