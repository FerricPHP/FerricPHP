<?php
// Expected output: PHP 8.5, see ../candidates_16_to_25_fast_paths.rs.
mt_srand(42); function noise($n){$s='';while(strlen($s)<$n)$s.=pack('V',mt_rand());return substr($s,0,$n);} 
$in=['',"a",str_repeat('a',20000),str_repeat('abc',40000),noise(30000),str_repeat(noise(977),60),str_repeat("The quick brown fox. ",9000),str_repeat("\xff\0",12000).'x',noise(10001),str_repeat(noise(33),1000)];
foreach($in as $i=>$d) foreach([1,4,9] as $b) foreach([0,1,30,250] as $w) { $c=bzcompress($d,$b,$w); echo "$i $b $w ",strlen($c),' ',md5($c),"\n"; if(bzdecompress($c)!==$d) echo "BAD\n"; }
