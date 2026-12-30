<?php
// Expected output: PHP 8.5, see ../candidates_16_to_25_fast_paths.rs.
mt_srand(42); function noise($n){$s='';while(strlen($s)<$n)$s.=pack('V',mt_rand());return substr($s,0,$n);} 
$text=str_repeat("The quick brown fox jumps over the lazy dog. ",400); $mix=''; for($i=0;$i<3000;$i++)$mix.=chr(mt_rand(0,3)).substr($text,mt_rand(0,1000),mt_rand(1,60));
$in=['e'=>'','a'=>'a','ab'=>'ab','abc'=>'abc','z300'=>str_repeat("\0",300),'z1M'=>str_repeat("ab",50000),'text'=>$text,'n100'=>noise(100),'n70k'=>noise(70000),'mix'=>$mix,'p258'=>str_repeat('x',258),'p259'=>str_repeat('x',259),'long'=>noise(200).str_repeat('q',4095).noise(200)];
foreach(range(0,8) as $k) $in["l$k"]=substr($mix,$k*31,4080+$k);
foreach($in as $n=>$d) { for($l=-1;$l<=9;$l++) { $a=gzcompress($d,$l); $b=gzdeflate($d,$l); $c=gzencode($d,$l); $e=gzcompress($d,$l,ZLIB_ENCODING_GZIP); echo "$n $l ",md5($a.$b.$c.$e),' ',strlen($b),"\n"; if(gzuncompress($a)!==$d||gzinflate($b)!==$d||gzdecode($c)!==$d||zlib_decode($a)!==$d||zlib_decode($b)!==$d||zlib_decode($c)!==$d) echo "BAD\n"; } }
$d=gzcompress($text); $r=gzdeflate($text); $g=gzencode($text);
foreach([0,1,2,3,10,18,50,strlen($r)-1,strlen($r)] as $n) foreach(['gzuncompress'=>$d,'gzinflate'=>$r,'gzdecode'=>$g,'zlib_decode'=>$g] as $f=>$s) { echo "$f trunc $n: "; $o=$f(substr($s,0,$n)); echo $o===false?'false':md5($o),"\n"; }
foreach([0,1,17999,18000,18001,-1,100000] as $m) foreach(['gzuncompress'=>$d,'gzinflate'=>$r,'gzdecode'=>$g,'zlib_decode'=>$g] as $f=>$s) { echo "$f max $m: "; try{$o=$f($s,$m); echo $o===false?'false':strlen($o),"\n";}catch(Error $e){echo $e->getMessage(),"\n";} }
foreach([0,1,2,5,30,60] as $p) foreach(['gzuncompress'=>$d,'gzinflate'=>$r,'gzdecode'=>$g,'zlib_decode'=>$d] as $f=>$s) { $s[$p]=chr(ord($s[$p])^0x55); echo "$f bad $p: "; $o=$f($s); echo $o===false?'false':md5($o),"\n"; }
foreach(['gzuncompress'=>$d,'gzinflate'=>$r,'gzdecode'=>$g,'zlib_decode'=>$g] as $f=>$s) { $o=$f($s.'trailing'); echo $f,$o===false?'false':strlen($o),"\n"; }
echo var_export(gzdecode($g.$g)===$text,true),"\n"; try{gzcompress('a',10);}catch(Error $e){echo $e->getMessage(),"\n";} try{gzencode('a',1,3);}catch(Error $e){echo $e->getMessage(),"\n";}
