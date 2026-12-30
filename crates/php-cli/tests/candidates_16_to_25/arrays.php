<?php
// Expected output: PHP 8.5, see ../candidates_16_to_25_fast_paths.rs.
class D { public function __construct(public $n) {} public function __destruct() { echo "~{$this->n} "; } public function __toString(): string { return "s{$this->n}"; } }
function st(string $l, array $a) { $k=key($a); $o=$a; try { $o[]='NEXT'; } catch (Error $e) { $o=['FULL'=>1]; } echo $l,': ',json_encode($a),' key=',var_export($k,true),' next=',array_key_last($o),' list=',var_export(array_is_list($a),true); mt_srand(7); if ($a) echo ' r=',json_encode(array_rand($a,(int)ceil(count($a)/2))); echo "\n"; }
function L(...$v) { return $v; }
function H($n,$p='k') { $a=[]; for($i=0;$i<$n;$i++) $a[$p.$i]=$i; return $a; }
function adv($a,$n) { while($n--) next($a); return $a; }
function holes($n,$m,$r) { $a=range(0,$n-1); foreach($a as $k=>$_) if($k%$m<$r) unset($a[$k]); return $a; }
// merge
st('m1', array_merge(L(1,2,3), L(4,5)));
st('m2', array_merge(adv(L(1,2,3),2), L(4,5)));
st('m3', array_merge(adv(H(5),3), H(3,'z'), ['k1'=>'x']));
st('m4', array_merge(adv(H(5),3), L(1,2)));
st('m5', array_merge(holes(10,3,1), L(7)));
st('m6', array_merge([5=>1,9=>2], ['a'=>1]));
st('m7', array_merge([], adv(H(4),2)));
st('m8', array_merge(adv(H(4),2), []));
st('m9', array_merge(adv(H(4),2)));
st('m10', array_merge(adv(L(1,2,3,4),2)));
st('m11', array_merge(['5'=>'a','x'=>1], ['x'=>2], [3], ['y'=>[1]], ['x'=>new ArrayObject]));
$x=[1,2,3]; $y=array_merge($x,$x); $x[]=4; st('m12',$y); st('m13',$x);
$r=5; $x=['a'=>&$r,'b'=>1]; $y=array_merge($x,['b'=>2]); $r=6; st('m14',$y); unset($r); $y=array_merge($x,['c'=>1]); $y['a']=77; st('m15',$x);
$x=array_merge(['a'=>new D(1),'b'=>new D(2)],['a'=>new D(3)],['b'=>0]); echo "after\n"; unset($x); echo "\n";
try { array_merge([1], 2); } catch (TypeError $e) { echo $e->getMessage(),"\n"; }
st('m16', array_merge(...[[1],[2],[3]])); st('m17', array_merge());
$big=[]; for($i=0;$i<2000;$i++) $big=array_merge($big,["k$i"=>$i,$i]); echo md5(json_encode($big)),"\n";
$big=[]; for($i=0;$i<2000;$i++) $big=array_merge($big,[$i,"$i"]); echo md5(json_encode($big)),"\n";
// replace
st('r1', array_replace(adv(L(1,2,3),1), [1=>'b',5=>'f']));
st('r2', array_replace(adv(H(4),2), ['k2'=>'x','q'=>1], ['q'=>2]));
st('r3', array_replace(holes(12,4,2), [0=>'z',3=>'t']));
st('r4', array_replace([1,2],[]));
$x=[new D(4),new D(5)]; $x=array_replace($x,[1=>new D(6)],[0=>1]); echo "after\n"; unset($x); echo "\n";
$x=array_replace([new D(4),new D(5)],[1=>new D(6)],[0=>1]); echo "after\n"; unset($x); echo "\n";
st('rr1', array_replace_recursive(['a'=>[1,2,['z'=>1]],'b'=>1], ['a'=>[1=>'x',2=>['y'=>2]],'b'=>[3]], ['b'=>4,'c'=>['d'=>1]]));
$q=[1,2]; $x=['a'=>&$q]; $y=array_replace_recursive($x,['a'=>[1=>'R']]); st('rr2',$y); st('rr3',$x);
$q=[1]; $x=['a'=>&$q]; $z=['a'=>&$q]; try { $y=array_replace_recursive($x,$z); st('rr4',$y);} catch(Error $e){echo $e->getMessage(),"\n";}
$rec=['a'=>1]; $rec['s']=&$rec; try { $y=array_replace_recursive($rec,$rec); echo count($y),"\n"; } catch(Error $e){echo get_class($e),$e->getMessage(),"\n";}
// filter
foreach ([L(0,1,2,null,'0','a','',[],[0],0.0,-0.0,'0.0',false,true), adv(H(6),3), holes(20,5,2), [], ['a'=>0,'b'=>'x',3=>'',7=>7], [NAN,1]] as $i=>$a) {
  st("f$i", array_filter($a)); st("fo$i", $a);
  st("fc$i", array_filter($a, fn($v)=>is_int($v))); st("fk$i", array_filter($a, fn($k)=>$k!=='k1' && $k!==0, ARRAY_FILTER_USE_KEY)); st("fb$i", array_filter($a, fn($v,$k)=>(string)$k!=='2', ARRAY_FILTER_USE_BOTH)); }
st('ftmp', array_filter(adv(L(0,1,2,0,3),3))); st('ftmp2', array_filter(adv(H(8),5)));
$x=array_filter([new D(7),0,new D(8)]); echo "after\n"; unset($x); echo "\n";
try { array_filter([1,2,3], function($v){ if($v==2) throw new Exception('x'); return true; }); } catch(Exception $e) { echo "thrown\n"; }
$w=[1,2,3]; st('fm', array_filter($w, function(&$v){ return $v++>1; })); st('fm2',$w);
// key case
foreach ([H(4), ['AbC'=>1,'abc'=>2,3=>4], L(1,2), [], adv(['A'=>1,'b'=>2,'C'=>3],2), holes(9,3,1), ["\xc4X"=>1], [str_repeat('Q',300)=>1]] as $i=>$a) { foreach([CASE_LOWER,CASE_UPPER,0,1] as $c) { $r=array_change_key_case($a,$c); echo md5(serialize($r)),' '; } st("kc$i", $i<6?array_change_key_case($a,CASE_UPPER):[]); st("kc$i", $i<6?array_change_key_case($a):[]); }
st('kct', array_change_key_case(adv(H(5),2))); st('kct2', array_change_key_case(adv(H(5),2),CASE_UPPER));
// count_values, unique
st('cv', array_count_values(['1',1,'a','A','a','01',PHP_INT_MAX,(string)PHP_INT_MAX,'-0','-5',-5]));
st('cv2', array_count_values([1.5,1,null,true,[1],'x',new ArrayObject])); st('cv3', array_count_values([]));
$rv='q'; st('cv4', array_count_values([&$rv,'q',&$rv]));
$sets=[ [1,'1',1.0,true,'01','1.0',2,'2','a','A','a'], [3,1,3,2,1,PHP_INT_MIN,PHP_INT_MAX,PHP_INT_MIN], ['b','a','b','c','a','10','1e1'], [null,'',0,false,'0',[]], ['x'=>'q','y'=>'q','z'=>'r'], [], [new D(1),new D(1),new D(2)], array_map(fn($i)=>$i*64%1000, range(0,300)), array_map(fn($i)=>"v".($i%37), range(0,300)), [1.5,'1.5',1.50,'1.50'], [[1],[1],[2]], [NAN,NAN,INF,-INF]];
foreach ($sets as $i=>$a) foreach ([null,SORT_STRING,SORT_REGULAR,SORT_NUMERIC,99] as $f) { try { $r=$f===null?array_unique($a):array_unique($a,$f); echo "u$i,",var_export($f,true),': ',md5(@serialize(array_map(fn($v)=>is_object($v)?(string)$v:(is_float($v)?(string)$v:$v),$r))),' ',implode(',',array_keys($r)),"\n"; } catch (Throwable $e) { echo get_class($e),$e->getMessage(),"\n"; } }
// sorts
foreach ($sets as $i=>$a) { if($i==6) continue; foreach(['sort','rsort','asort','arsort','ksort','krsort'] as $fn) foreach([SORT_REGULAR,SORT_STRING,SORT_NUMERIC,SORT_STRING|SORT_FLAG_CASE,SORT_NATURAL,SORT_NATURAL|SORT_FLAG_CASE] as $f) { if($i==11||$i==10&&$f) continue; $b=adv($a,2); @$fn($b,$f); mt_srand(3); echo "$i $fn $f ",md5(serialize($b)),' ',var_export(key($b),true),' ',json_encode($b?array_rand($b,max(1,count($b)>>1)):0)===null,"\n"; } }
$strs=['banana','apple','cherry','10','9','1e1','010',"a\0b","a",'']; foreach(['sort','rsort','asort','arsort'] as $fn) foreach([0,2] as $f){ $b=$strs; $fn($b,$f); echo json_encode($b),"\n"; $c=['pear','fig','apple','fig','kiwi']; $d=$c; $fn($c,$f); echo json_encode($c),json_encode($d),"\n"; }
$h=holes(30,4,2); foreach(['asort','arsort','sort','shuffle'] as $fn){ $b=$h; mt_srand(5); $fn($b); st($fn,$b);} 
foreach ([['x'=>1],[1000=>1],[-3=>1]] as $add) { $b=holes(100,5,2)+$add; mt_srand(3); echo json_encode(array_rand($b,30)),"\n"; $b=holes(100,5,2); $b[array_key_first($add)]=1; mt_srand(3); echo json_encode(array_rand($b,30)),"\n"; for($t='',$i=0;$i<20;$i++) $t.=array_rand($b).','; echo $t,"\n"; }
$b=holes(64,4,1); foreach($b as $k=>&$v){ if($k==9){ $b['new']=1; unset($b[10]); } if($k===21) $b['two']=2; echo $k,' '; } unset($v); echo "\n";
