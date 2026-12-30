<?php
// Expected output: PHP 8.5, see ../candidates_16_to_25_fast_paths.rs.
$t=tempnam(sys_get_temp_dir(),'w3'); 
$bodies=["", "\n", "a", "a\nb", "a\r\nb\r\n", "x\ry\rz", str_repeat('l',8191)."\n".str_repeat('m',8192)."\nend", str_repeat("line of text\n",3000), "a\0b\nc\0\n", str_repeat('q',20000)];
foreach($bodies as $i=>$b){ file_put_contents($t,$b); foreach([0,1] as $auto){ @ini_set('auto_detect_line_endings',(string)$auto);
 foreach([null,1,2,5,8192,8193,100000] as $n){ $f=fopen($t,'r'); $h=hash_init('md5'); $c=0; while(($l=$n===null?fgets($f):fgets($f,$n))!==false){ hash_update($h,strlen($l).':'.$l.ftell($f)); $c++; if($c>30000)break; } echo "$i $auto ",var_export($n,true)," $c ",hash_final($h),' ',var_export(feof($f),true),"\n"; fclose($f);} }
 echo md5(serialize([file($t),file($t,FILE_IGNORE_NEW_LINES),file($t,FILE_IGNORE_NEW_LINES|FILE_SKIP_EMPTY_LINES),file($t,FILE_SKIP_EMPTY_LINES)])),' ',md5(file_get_contents($t)),' ',md5((string)@file_get_contents($t,false,null,3,10)),"\n";
 $f=fopen($t,'r+'); $o=''; $o.=fread($f,3).'|'.fgetc($f).'|'.stream_get_line($f,100,"\n").'|'.ftell($f); fseek($f,1); $o.=fgets($f); fwrite($f,'WW'); fseek($f,0); $o.=stream_get_contents($f); ftruncate($f,2); rewind($f); $o.=fread($f,100); echo md5($o),"\n"; fclose($f);
}
$csv=["a,b,c\n","\"a\"\"b\",c\n","\"multi\nline\",x\r\n","a, \"b\" ,c\n"," lead,trail \n","\"unterminated,abc\n","\n",",,\n","\"a\"b\"c\",d\n","a\\\"b,\"c\\\"d\",e\n","\"\xc3\xa9\",\xff\n","'q,r',s\n","1;2;3\n","\"a\\\\\",b\n","x","a,\"b\n\nc\",d\ne,f\n","\"\"\n","\"a\" \"b\",c\n", str_repeat('z',9000).",\"".str_repeat("y\n",5000)."\",end\n"];
foreach($csv as $i=>$c) foreach([[',','"','\\'],[',','"',''],[';',"'",'\\'],["\t",'"','"']] as $k=>[$s,$q,$e]) { file_put_contents($t,$c.$c."last,1"); $f=fopen($t,'r'); $o=[]; while(($r=fgetcsv($f,null,$s,$q,$e))!==false) $o[]=$r; fclose($f); $x=str_getcsv($c,$s,$q,$e); echo "csv $i $k ",md5(serialize($o)),' ',md5(serialize($x)),' ',strlen($c)<100?json_encode([$o,$x],JSON_INVALID_UTF8_SUBSTITUTE):'',"\n"; $f=fopen($t,'w+'); foreach($o as $r) fputcsv($f,$r,$s,$q,$e); rewind($f); echo md5(stream_get_contents($f)),"\n"; fclose($f); }
$d=sys_get_temp_dir().'/w3d'.getmypid(); mkdir($d); mkdir("$d/a"); touch("$d/a/f"); symlink('a',"$d/l"); symlink('loop',"$d/loop");
$rel=fn($p)=>is_string($p)?str_replace($d,'D',$p):var_export($p,true);
foreach(["$d/a/f","$d/l/f","$d/a/../a/./f","$d//a//f","$d/a/f/","$d/nope","$d/loop","$d/a/","","."] as $p) for($j=0;$j<2;$j++) echo $rel($p),' => ',$p==='.'?var_export(realpath($p)===getcwd(),true):$rel(realpath($p)),"\n" ;
realpath("$d/l/f"); unlink("$d/l"); mkdir("$d/b"); touch("$d/b/f"); symlink('b',"$d/l"); echo $rel(realpath("$d/l/f")),"\n"; rename("$d/a","$d/c"); echo $rel(realpath("$d/a/f")),' ',$rel(realpath("$d/c/f")),"\n"; clearstatcache(true); echo $rel(realpath("$d/l/f")),$rel(realpath("$d/a/f")),"\n";
unlink("$d/c/f"); echo $rel(realpath("$d/c/f")),"\n"; file_put_contents("$d/c/f",'x'); echo $rel(realpath("$d/c/f")),"\n"; chdir($d); echo $rel(realpath('c/f')),"\n"; echo $rel(realpath('../'.basename($d).'/c')),"\n";
foreach(["$d/c/f","$d/b/f"] as $p) unlink($p); unlink("$d/l"); unlink("$d/loop"); rmdir("$d/b"); rmdir("$d/c"); rmdir($d); unlink($t);
