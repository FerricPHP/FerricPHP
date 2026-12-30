<?php
// Expected output: PHP 8.5, see ../candidates_16_to_25_fast_paths.rs.
class D { public function __construct(public $n) {} }
function ids($l){ $o=[]; for($i=0;$i<8;$i++) $o[]=new D(0); echo $l,' ',implode(',',array_map('spl_object_id',$o)),"\n"; }
ids('start');
$x=[new D(1),new D(2),new D(3)]; unset($x); ids('unset');
$x=array_merge(['a'=>new D(1),'b'=>new D(2)],['a'=>new D(3)],['b'=>0]); unset($x); ids('merge');
$x=array_merge([new D(1),new D(2)],[new D(3)]); unset($x); ids('mergel');
$x=[new D(4),new D(5)]; $x=array_replace($x,[1=>new D(6)],[0=>1]); unset($x); ids('replace');
$x=array_replace([new D(4),new D(5)],[1=>new D(6)],[0=>1]); unset($x); ids('replace2');
$x=array_replace_recursive([new D(4),[new D(5)]],[1=>[new D(6)]],[0=>1]); unset($x); ids('rr');
$x=array_filter([new D(7),0,new D(8)]); unset($x); ids('filter');
$x=array_filter([new D(7),0,new D(8),null,new D(9)],fn($v)=>is_object($v)&&$v->n!=8); unset($x); ids('filter2');
try { array_count_values([new D(1),new D(2)]); } catch(Error $e){} ids('cv');
$y=@array_count_values([1.5,1,null,true,[1],'x',new ArrayObject]); ids('cv2');
$x=array_change_key_case(['A'=>new D(1),'a'=>new D(2),'b'=>new D(3)]); unset($x); ids('kc');
$x=array_unique([new D(1),new D(1),new D(2)],SORT_REGULAR); unset($x); ids('uniq');
$x=[new D(2),new D(1),new D(3)]; sort($x); unset($x); ids('sort');
$a=[1,2,new D(3)]; $a=array_merge($a,[new D(4)]); unset($a); ids('own');
try { array_filter([1,2,3], function($v){ if($v==2) throw new Exception('x'); return true; }); } catch(Exception $e) {} unset($e); ids('thr');
try { array_merge([1], 2); } catch (TypeError $e) {} ids('te'); unset($e); ids('te2');
foreach ([1,2] as $q) { try { array_unique([new D(1),new D(1),new D(2)]); } catch (Throwable $e) {} } ids('uq2'); unset($e); ids('uq3');
$rec=['a'=>1]; $rec['s']=&$rec; try { array_replace_recursive($rec,$rec);} catch(Error $e){} unset($e); ids('rec');
