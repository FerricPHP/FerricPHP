<?php
// Whether the array a function or a literal makes is a list with holes or a
// hash, as C decides it from the table's size and the keys: the hole positions
// change what array_rand() picks, and debug_zval_dump() says "packed".
function lay($a) {
  if (!$a) return 'empty ' . json_encode(key($a));
  $picks = [];
  for ($i = 0; $i < 12; $i++) { mt_srand($i); $picks[] = array_rand($a); }
  ob_start();
  debug_zval_dump($a);
  $list = str_contains(strtok(ob_get_clean(), "\n"), 'packed');
  return ($list ? 'list ' : 'hash ') . implode(',', $picks) . ' at ' . json_encode(key($a));
}
function t($n,$a){ echo $n,' ',is_array($a)?lay($a):var_export($a,true),"\n"; }
class C { const A=[3=>1,5=>2]; public $p=[3=>1]; static $q=[9=>1,2=>3]; const B=[1=>1,0=>2]; const E=[...[1,2],3]; }
$one=1; $k=3; $s='4';
t('constA',C::A); t('constB',C::B); t('constE',C::E); t('prop',(new C)->p); t('st',C::$q);
t('lit1',[3=>$one,5=>2]); t('lit2',[$k=>1,$s=>2]); t('lit3',[9=>$one]); t('lit4',[$one,2=>$one]); t('lit5',[8=>$one,1=>1]); t('lit6',[1=>$one,'a'=>2]);
t('lit7',[7=>$one,1=>1]); t('lit8',[5=>$one,$one]); t('lit9',[-3=>$one,$one]); t('lit10', ['3'=>$one]); t('lit11',[true=>$one]); t('lit12',[9=>1,2=>2,3=>3,4=>4,5=>5,6=>6,7=>7,8=>8,1=>9]);
t('lit13',[9=>$one,2=>2,3=>3,4=>4,5=>5,6=>6,7=>7,8=>8,1=>9]);
t('wc2',str_word_count("hi there you",2)); t('wc2b',str_word_count("   hi there you",2)); t('cc1',count_chars("\x01\x03",1)); t('cc1b',count_chars("ab",1));
t('grep',preg_grep('/b/',['a','b','c','b'])); t('grepk',preg_grep('/b/',['x'=>'a',2=>'b',4=>'b'])); t('split',preg_split('/,/','a,,b',-1,PREG_SPLIT_NO_EMPTY));
preg_match_all('/(a)|(b)/','ab',$m); t('pma',$m); preg_match_all('/(a)|(b)/','ab',$m,PREG_SET_ORDER); t('pma2',$m[1]); preg_match('/(a)?(b)/','b',$m); t('pm',$m); preg_match('/(a)?(b)/','b',$m,PREG_UNMATCHED_AS_NULL); t('pm2',$m);
t('sfa',SplFixedArray::fromArray([3=>1,5=>2],true)->toArray());
t('flips',array_flip(['1','3'])); t('combs',array_combine(['1','3'],[1,2])); t('fks',array_fill_keys(['3','5'],1)); t('fks9',array_fill_keys(['9','5'],1));
t('ini',parse_ini_string("1=a\n2=b")); t('ini2',parse_ini_string("[s]\n1=a\n2=b\nx[3]=1\nx[4]=1",true)['s']['x']);
parse_str('a[1]=x&a[2]=y',$o); t('psn',$o['a']); parse_str('a[]=x&a[]=y',$o); t('psn2',$o['a']); parse_str('9=1&10=2&1=3&4=4&5=5&6=6&7=7&8=8&2=2&11=1',$o); t('ps10',$o); parse_str('1=1&2=2&3=3&4=4&5=5&6=6&7=7&8=8&9=2&10=1',$o); t('ps10b',$o); parse_str(' 1=1&2=2',$o); t('pssp',$o); parse_str('%31=1&2=2',$o); t('pspc',$o); parse_str('=1&2=2',$o); t('pse',$o);
t('jb',json_decode('{"12":1,"5":2,"1":1,"2":1,"3":1,"4":1,"6":1,"7":1,"8":1}',true)); t('jc',json_decode('[{"a":1,"b":1,"c":1,"d":1,"e":1,"f":1,"g":1,"h":1,"i":1},{"12":1,"13":2}]',true)[1]); t('jd',json_decode('{"7":1,"8":2,"20":3}',true)); t('je',json_decode('{"7":1,"6":2,"x":3}',true));t('jneg',json_decode('{"-7":1,"6":2,"x":3}',true));
$big=range(0,19); t('dkb',array_diff_key($big,array_flip(range(0,9)))); t('ikb',array_intersect_key($big,[12=>1,13=>1])); t('ikb2',array_intersect_key($big,[5=>1,13=>1])); t('dab',array_diff_assoc($big,range(0,9))); t('adb',array_diff($big,range(0,9))); t('aib',array_intersect($big,[12,13])); t('dub',array_diff_ukey($big,array_flip(range(0,9)),fn($a,$b)=>$a<=>$b)); t('duab',array_udiff_assoc($big,range(0,9),fn($a,$b)=>$a<=>$b)); t('filterb',array_filter($big,fn($v)=>$v>9)); t('sliceb',array_slice($big,10,3,true)); t('sliceb2',array_slice($big,2,3,true)); t('chunkb',array_chunk($big,3,true)[2]); t('chunkb2',array_chunk($big,3,true)[4]); t('uniqb',array_unique([1,1,1,1,1,1,1,1,1,1,2,3])); t('flipb',array_flip(range(5,20))); t('combb',array_combine(range(12,30),range(12,30)));
t('mapk',array_map(null,['a'=>1,2=>2])); t('col0',array_column([['i'=>3,'v'=>1]],null,'i')); t('fillbig',array_fill(5,9,1)); t('fill77',array_fill(7,8,1)); t('fill87',array_fill(8,7,1));
$so=new SplObjectStorage; $dll=new SplDoublyLinkedList; $dll->push(1); $dll->push(2); t('dll',iterator_to_array($dll)); $q=new SplPriorityQueue; $q->insert(1,1);$q->insert(2,2); t('pq',iterator_to_array($q)); $h=new SplMinHeap; $h->insert(3);$h->insert(4); t('heap',iterator_to_array($h));
t('replr',array_replace([1,2],[5=>1])); t('replr2',array_replace([],[5=>1])); t('mrec',array_merge_recursive(['a'=>[3=>1]],['a'=>[5=>1]])['a']); t('rrec',array_replace_recursive(['a'=>[3=>1]],['a'=>[5=>1]])['a']);
function g(){ yield 3=>1; yield 5=>2; } t('gen',iterator_to_array(g())); t('spread',[...['a'=>1],...[1,2]]); t('spread2',[5=>1,...[1,2]]);
function v(...$a){return $a;} t('var',v(...[1,2],...['x'=>1])); function a2(){return func_get_args();} t('fga',a2(1,2));
$x=[]; $x[5]=1; $x[6]=1; t('dyn',$x); $x=[]; $x[8]=1; t('dyn8',$x); $x=[]; $x['3']=1; t('dyns',$x); $x=null; $x[3][4]=1; t('nest',$x[3]); $x=[]; $x[3]??=1; t('coal',$x); $x=[]; $r=&$x[3]; t('ref',$x); [$z[3],$z[1]]=[1,2]; t('lst',$z); 
$st=(function(){static $s=[]; $s[4]=1; $s[2]=1; return $s;})(); t('sta',$st);
$srt=['x'=>'b','a'=>'c']; usort($srt,fn($a,$b)=>strcmp($a,$b)); t('us',$srt); $srt=$x=[1=>'b',0=>'c']; sort($srt); t('ss',$srt); $h2=['a'=>1,0=>'b',1=>'a',2=>'c']; unset($h2['a']); $y=$h2; sort($y); t('sh',$y); $y=$h2; rsort($y); t('rsh',$y); $y=$h2; usort($y,'strcmp'); t('ush',$y); $y=$h2; sort($y,SORT_STRING|SORT_FLAG_CASE); t('shc',$y); $y=$h2; shuffle($y); t('shuf',array_fill_keys(array_keys($y),1)); $y=$h2; array_multisort($y); t('msh',$y); $y=[0=>1.5,1=>'a',2=>null]; usort($y,fn($a,$b)=>0); t('uss',$y);
$y=$h2; array_splice($y,0,0); t('spl0',$y); $y=$h2; array_splice($y,1,1); t('spl1',$y); $y=[3=>1,5=>2]; array_splice($y,1,0,[9]); t('spl2',$y);
foreach (['a[1]=x', 'a[1]=x&a[2]=x', 'a[0]=1&a[1]=1', 'a[]=1&a[]=2', 'a[2][3]=1', 'a[2][]=1&a[2][3]=1', 'a[]=1&a[3]=2', 'a[b]=1', 'a[0]=1&a[3]=2',
  'a[0]=1&a[1]=1&a[3]=2', 'a[0]=1&a[1]=1&a[2]=1&a[3]=1&a[7]=2', 'a[0]=1&a[1]=1&a[3]=1&a[7]=2&a[]=3', 'a[-1]=1', 'a[0]=1&a[2]=1&a[1]=3'] as $q) {
  parse_str($q, $o);
  t($q, $o['a']);
  if (is_array($o['a'][2] ?? 0)) t(' [2]', $o['a'][2]);
}
// The set functions, a list or a hash whose keys are small, one or many kept.
$bases = [[1, 2, 3], [1 => 1, 2 => 2], [5 => 1, 6 => 2], [20 => 1, 3 => 2], [3 => 5, 'b' => 2], range(1, 20)];
foreach ([['a' => 1, 1 => 2, 2 => 3], ['a' => 1, 20 => 2, 3 => 3]] as $h) { unset($h['a']); $bases[] = $h; }
foreach ($bases as $i => $x) foreach ([[1], [2 => 1, 3 => 4], [5 => 9], [12 => 1, 13 => 2, 1 => 2]] as $j => $c) {
  t("$i.$j intersect_key", array_intersect_key($x, $c));
  t("$i.$j diff_key", array_diff_key($x, $c));
  t("$i.$j diff_assoc", array_diff_assoc($x, $c));
  t("$i.$j diff", array_diff($x, $c));
  t("$i.$j diff one", array_diff(array_slice($x, 1, 1, true), $c));
  t("$i.$j slice", array_slice($x, 1, 2, true));
  t("$i.$j flip", array_flip($x));
  t("$i.$j json", json_decode(json_encode((object) $x), true));
  t("$i.$j query", (function () use ($x) { parse_str(http_build_query($x), $o); return $o; })());
  $y = $x; foreach ($c as $k => $_) unset($y[$k]); t("$i.$j unset", $y);
  $y = $x; asort($y); t("$i.$j asort", $y);
  $y = array_slice($x, 1, 1, true); uasort($y, fn($a, $b) => $a <=> $b); t("$i.$j uasort one", $y);
  $y = array_slice($x, 1, 1, true); usort($y, fn($a, $b) => $a <=> $b); t("$i.$j usort one", $y);
  $y = $x; $y += $c; t("$i.$j plus", $y);
}

// Table sizes, which decide whether a key further on leaves a list a list.
function first_line($a){ ob_start(); debug_zval_dump($a); echo strtok(ob_get_clean(), "\n"), ' ', json_encode($a), "\n"; }
$b = [2=>1]; foreach ([[0=>9,1=>[1]], [9, [1], 3], [0,1,3=>4], ['k'=>1, 0=>9, 1=>8]] as $src) {
 $a = array_diff_key($src, $b); $x = $a; $x[11]=1; first_line($x);
 $y=$a; usort($y, fn($q,$r)=>0); $x=$y; $x[11]=1; first_line($x); $y[11]=1; first_line($y);
 $o = new ArrayObject($a); $o[11]=1; first_line($o->getArrayCopy());
 foreach (['array_values','array_reverse','array_filter','array_unique','array_merge'] as $f) { $y = $f($a); $y[11]=1; echo $f,' '; first_line($y); }
 $y = $a; shuffle($y); $y[11]=1; echo 'shuffle '; first_line($y);
 $y = $a; sort($y); $y[11]=1; echo 'sort '; first_line($y); $y = $a; $y[]=1;$y[11]=1; echo 'push '; first_line($y); }
// Of nothing left, the first key makes a list or a hash; what an integer key
// far above a list doubles; a selection is as large as if it had grown.
foreach ([[0], ['a' => 0], [1 => 0, 5 => null]] as $a) {
  foreach ([fn($a) => array_filter($a), fn($a) => array_filter($a, 'boolval'), fn($a) => array_filter($a, fn($v) => (bool) $v), fn($a) => array_diff_key($a, $a)] as $f) {
    $b = $f($a); $b[] = 1; first_line($b); $b = $f($a); $b[3] = 1; first_line($b); $b = $f($a); $b['k'] = 1; first_line($b);
  }
  unset($a[0], $a['a'], $a[1], $a[5]); shuffle($a); first_line($a); $a[2] = 1; first_line($a);
}
$src = []; for ($i = 0; $i < 60; $i++) $src["key$i"] = $i < 7 ? $i + 1 : 0;
foreach ([fn($a) => array_filter($a), fn($a) => array_filter($a, 'boolval'), fn($a) => array_filter($a, fn($v) => (bool) $v), 'array_unique'] as $f) {
  $b = $f($src); unset($b['key1'], $b['key3'], $b['key4']);
  foreach (['x', 'y', 'z'] as $k) { $b[$k] = 1; mt_srand(4); echo json_encode([array_rand($b), array_rand($b), array_rand($b), array_rand($b)]), ' '; }
  echo "\n";
}
$a = [9 => 1]; for ($i = 0; $i < 7; $i++) $a[] = $i; sort($a); asort($a); unset($a[2], $a[3]);
foreach ([20, 21, 22] as $k) { $a[$k] = 1; mt_srand(4); echo json_encode([array_rand($a), array_rand($a), array_rand($a)]), ' '; }
echo "\n";
// The set functions and the sorts: the size again.
$k = []; for ($i = 0; $i < 20; $i++) $k["s$i"] = $i;
foreach ([range(0, 19), array_map('strval', range(0, 19)), $k, array_map('strval', $k), [5 => 7] + range(0, 19)] as $a) {
  $most = array_slice($a, 0, 15, true); $few = [$a[15] ?? 15, $a[17] ?? 17];
  foreach ([array_diff($a, $most), array_diff($a, $most, []), array_diff($a, $most, range(100, 140)), array_diff_key($a, $most), array_diff_assoc($a, $most), array_intersect($a, $few), array_intersect_key($a, [15 => 1, 17 => 1, 's15' => 1]), array_intersect_assoc($a, $few + [15 => 15]), array_diff($a, range(3, 19))] as $b) {
    first_line($b); $b[] = 1; $b[12] = 2; first_line($b); unset($b[array_key_last($b)]); $b['x'] = 1; $b['y'] = 2; mt_srand(7); echo json_encode([array_rand($b), array_rand($b), array_rand($b)]), "\n";
  }
}
foreach (['sort', 'rsort', 'asort', 'arsort', 'krsort'] as $f) foreach ([[9 => 3, 7 => 1], ['a' => 'x', 'b' => 'w'], ['a' => 2, 3 => 'z', 4 => 1.5]] as $a) {
  for ($i = 20; $i < 32; $i++) $a[$i] = $i; for ($i = 20; $i < 32; $i++) unset($a[$i]);
  $f($a); $a[30] = 1; first_line($a);
}
