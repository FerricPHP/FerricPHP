<?php
// XSLT: what the compiled instructions, attribute value templates and the
// XPath engine under them show: output, messages and their order, errors of
// stylesheets that do not compile, keys, sorts, parameters, PHP functions.
chdir('/');
libxml_use_internal_errors(true);
function t($body,$top=''){ echo "== $body $top\n";
 $s=new DOMDocument; $s->loadXML('<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">'.$top.'<xsl:template match="/r"><o>'.$body.'</o></xsl:template></xsl:stylesheet>');
 $d=new DOMDocument; $d->loadXML('<r><a>A</a><b>B</b></r>');
 $p=new XSLTProcessor; 
 $r=@$p->importStylesheet($s); var_dump($r); if($r) var_dump($p->transformToXml($d));
 foreach(libxml_get_errors() as $x) echo "  ",trim($x->message),"\n"; libxml_clear_errors();
}
t('<x a="{}" b="{$u}"/><y/>');
t('<x b="{$u}" a="{}"/><xsl:message>M</xsl:message>');
t('<x b="1{" a="}"/>');
t('<x b="}" a="1{" c="{a+}"/>');
t('<x b="1{"/><xsl:value-of select="a+"/><x b="2{"/>');
t('<xsl:value-of select="a+"/><x b="2{"/><xsl:for-each/>','<xsl:template match="b"><z q="{"/></xsl:template><xsl:key name="k"/>');
t('<x b="2{"/>','<x xmlns="u" b="3{"/><xsl:variable name="v"><y b="4{"/></xsl:variable><xsl:key name="k"/>');
t('<x b="2{" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xsl:use-attribute-sets="{" xsl:foo="{"><y b="5{"/></x>');
t('<xsl:if test="{"><y b="5{"/></xsl:if>');
t('<x a="{a}}b"/>'); t('<x a="{a}b}"/>');t('<x a="}{a}"/>');t('<x a="}}{a}"/>');t('<x a="{{"/>');t('<x a="{{}"/>');t('<x a="{}{}{a}"/>');t('<x a="{ }"/>');t('<x a="{ {}"/>');t('<x a="{{}}"/>');
foreach(['e{a}}b','e{a}b}','e}{a}','e}}{a}','{{','e{{}','e{}{}{a}','e{ }','e{ {}','e{a','e{}','e}','e}}','e{$u}x','e{a+}'] as $v) t('<xsl:element name="'.$v.'"/>');
foreach(['e{a}}b','{{','e{ }','e{a','e}','e}}','e{$u}x'] as $v) t('<xsl:attribute name="'.$v.'"/>');
foreach(['e{a}}b','e{ }','e{a','e}','e}}','e{$u}x','x:e'] as $v) t('<xsl:processing-instruction name="'.$v.'"/>');
foreach(['{a}}b','{a','}','}}','{$u}x','{{'] as $v) t('<xsl:element name="p:e" namespace="'.$v.'"/>');
$m='<xsl:message>M</xsl:message>';
foreach(['a{}b}','x{a}y}','{}','a{}','}','{a}{$u}'] as $v) t('<x a="'.$v.'" b="1"><z/>'.$m.'</x>'.$m);
t('<x a="}" b="{$u}"/>'.$m);
t('<x a="{a}}" b="}"><xsl:attribute name="c">1</xsl:attribute></x>');
foreach(['e{a}}x}','{$u}','{}','{ }','{b/c}','a:{b}','e{a','e{}z'] as $v) { foreach(['element','attribute','processing-instruction'] as $n) t('<xsl:'.$n.' name="'.$v.'">v</xsl:'.$n.'>'.$m);}
foreach(['{$u}','{a+}','{b/c}','{a'] as $v) t('<xsl:element name="p:e" namespace="'.$v.'">v</xsl:element>'.$m);
foreach(['{$u}','{a+}','{b/c}','{a'] as $v) t('<xsl:attribute name="p:e" namespace="'.$v.'">v</xsl:attribute>'.$m);
foreach(['{a','{$u}','descend{b/c}ing','}','{a+}'] as $v) foreach(['order','data-type','lang','case-order'] as $k) t('<xsl:for-each select="*"><xsl:sort select="." '.$k.'="'.$v.'"/><xsl:value-of select="."/></xsl:for-each>'.$m);
foreach(['{a','{$u}','{b/c}','}','{a+}'] as $v) t('<xsl:element name="e" use-attribute-sets="'.$v.'">v</xsl:element>'.$m);
$m='<xsl:message>M</xsl:message>';
t('<xsl:element name="a:b">v</xsl:element>'.$m);
t('<xsl:element name="xmlns:b">v</xsl:element>'.$m);
t('<xsl:element name="xml:b">v</xsl:element>'.$m);
t('<xsl:element name="{\'xml:b\'}">v</xsl:element>'.$m);
t('<xsl:element name="{\'a:b\'}" namespace="">v</xsl:element>'.$m);
t('<xsl:element name="{\'a:b\'}" namespace="{b/c}">v</xsl:element>'.$m);
t('<xsl:choose><xsl:when xmlns:q="u" test="q:x or true()">w</xsl:when></xsl:choose>'.$m);
t('<xsl:choose><xsl:when test="q:x or true()">w</xsl:when></xsl:choose>'.$m);
t('<xsl:for-each select="a|b"><xsl:if test="position()=last()">w</xsl:if></xsl:for-each>'.$m);
t('<xsl:apply-templates select="a"><xsl:sort select="q:z"/></xsl:apply-templates>'.$m);
t('<xsl:call-template name="zz"/>'.$m);
t('<xsl:value-of select="$u"/>'.$m);
t('<xsl:copy-of select="$u"/>'.$m);
t('<xsl:if test="$u">x</xsl:if>'.$m);
t('<xsl:variable name="z" select="$u"/>'.$m);
t('<xsl:for-each select="3">x</xsl:for-each>'.$m);
t('<xsl:for-each select="$u">x</xsl:for-each>'.$m);
t('<xsl:apply-templates select="3"/>'.$m);
t('<xsl:apply-templates select="b[generate-id()=generate-id(current()/b)]"/>'.$m);
t('<xsl:value-of select="count(*[document(\'\',.)])"/>'.$m);
t('<xsl:variable name="v"><p>1</p></xsl:variable><xsl:for-each select="$v">x</xsl:for-each>'.$m);
t('<xsl:variable name="v"><p>1</p></xsl:variable><xsl:value-of select="$v"/><xsl:if test="$v">y</xsl:if>'.$m);
t('<xsl:apply-templates select="//text()"/>'.$m,'<xsl:template match="a[1]/text()">[<xsl:value-of select="position()"/>]</xsl:template><xsl:template match="b[last()]/text()">(<xsl:value-of select="position()"/>)</xsl:template>');
foreach(['xmlfoo:b','XML:b','xmlns:b','xm:b'] as $n) { t('<xsl:element name="'.$n.'">v</xsl:element>'); t('<xsl:element name="'.$n.'" namespace="u">v</xsl:element>'); t('<xsl:element name="{\''.$n.'\'}" namespace="u">v</xsl:element>');  t('<xsl:element name="{\''.$n.'\'}">v</xsl:element>');}
function sheet($s0){ echo "== $s0\n";
 $s=new DOMDocument; $s->loadXML($s0);
 $d=new DOMDocument; $d->loadXML('<r><a>A</a><b>B</b></r>');
 $p=new XSLTProcessor; 
 $r=@$p->importStylesheet($s); var_dump($r); if($r) var_dump($p->transformToXml($d));
 foreach(libxml_get_errors() as $x) echo "  ",trim($x->message),"\n"; libxml_clear_errors();
}
$x='xmlns:xsl="http://www.w3.org/1999/XSL/Transform"';
sheet('<xsl:stylesheet version="1.0" '.$x.' xmlns:q="urn:q" extension-element-prefixes="q"><xsl:template match="/r"><q:z a="{" b="}"><y c="{"/><xsl:fallback><y d="{"/></xsl:fallback></q:z></xsl:template></xsl:stylesheet>');
sheet('<xsl:stylesheet version="1.0" '.$x.' xmlns:q="urn:q" extension-element-prefixes="q"><xsl:template match="/r"><q:z a="{}" b="}"><xsl:fallback><y d="1"/></xsl:fallback></q:z></xsl:template></xsl:stylesheet>');
sheet('<x '.$x.' xsl:version="1.0" a="{"><y b="}"/></x>');
sheet('<x '.$x.' xsl:version="1.0" a="{\'}\'}"><y b="{/r/a}"/></x>');
sheet('<xsl:stylesheet version="1.0" '.$x.' xmlns:f="http://exslt.org/functions" xmlns:m="urn:m" extension-element-prefixes="f"><f:function name="m:g"><y b="{"/><f:result select="1"/></f:function><xsl:template match="/r"/></xsl:stylesheet>');
sheet('<xsl:stylesheet version="1.0" '.$x.'><xsl:attribute-set name="s"><xsl:attribute name="a"><y b="{"/></xsl:attribute></xsl:attribute-set><xsl:param name="p"><y b="}"/></xsl:param><xsl:template match="/r"><x xmlns:k="{" xsl:z="}" k:l="{a}"/></xsl:template></xsl:stylesheet>');
sheet('<xsl:stylesheet version="1.0" '.$x.'><xsl:template match="/r"><xsl:foo z="{"/><x a="{&#65;}&#x20AC;{a}"/><xsl:for-each select="a"><x p="{position()}/{last()}{../b}" xmlns:n="urn:n" n:q="{name()}"/></xsl:for-each></xsl:template></xsl:stylesheet>');
echo "-- value templates\n";
foreach (["{'}'}","{\"}\"}x","{}","a{}b","a}b","a{b","{{a}}","{{{a}}}","}}","{a}{b}","{a/","{a+}","{'a}'","","{1}{'x'}", "{\$v}","{\$u}","{concat('{',a,'}')}"] as $v) foreach (['lre','name'] as $k) {
 $e=htmlspecialchars($v);
 $b = $k=='lre' ? "<x a=\"$e\"/>" : "<xsl:element name=\"e\" namespace=\"$e\"/><xsl:attribute name=\"n\" namespace=\"$e\">v</xsl:attribute>";
 $s=new DOMDocument; $s->loadXML('<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:template match="/r"><xsl:variable name="v" select="7"/><o>'.$b.'</o></xsl:template></xsl:stylesheet>');
 $d=new DOMDocument; $d->loadXML('<r><a>A</a><b>B</b></r>');
 $p=new XSLTProcessor; echo "== $k $v: "; 
 $r=@$p->importStylesheet($s); var_dump($r); if($r) var_dump($p->transformToXml($d));
 foreach(libxml_get_errors() as $x) echo "  ",trim($x->message),"\n"; libxml_clear_errors();
}
echo "-- instructions\n";
$items=''; for($i=0;$i<8;$i++) $items.="<item id=\"$i\"><name>Item $i</name><price>".($i*1.5)."</price><cat>c".($i%5)."</cat></item>";
$x=new DOMDocument; $x->loadXML("<items>$items</items>");
$E=fn($b,$top='')=>'<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:q="urn:q" xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:str="http://exslt.org/strings" exclude-result-prefixes="php exsl str">'.$top.'<xsl:template match="/"><r>'.$b.'</r></xsl:template></xsl:stylesheet>';
$T=[
'valueof'=>$E('<xsl:for-each select="//item"><xsl:value-of select="name"/></xsl:for-each>'),
'literal'=>$E('<xsl:for-each select="//item"><b class="x">t</b></xsl:for-each>'),
'literalns'=>$E('<xsl:for-each select="//item"><q:b q:class="x"><c/></q:b></xsl:for-each>'),
'avt'=>$E('<xsl:for-each select="//item"><b class="{@id}-{name}"/></xsl:for-each>'),
'text'=>$E('<xsl:for-each select="//item"><xsl:text>abc</xsl:text></xsl:for-each>'),
'number'=>$E('<xsl:for-each select="//item"><xsl:number/></xsl:for-each>'),
'numberpos'=>$E('<xsl:for-each select="//item"><xsl:number value="position()" format="1. "/></xsl:for-each>'),
'position'=>$E('<xsl:for-each select="//item"><xsl:value-of select="position()"/><xsl:if test="position()!=last()">,</xsl:if></xsl:for-each>'),
'var'=>$E('<xsl:for-each select="//item"><xsl:variable name="v" select="name"/><xsl:value-of select="$v"/></xsl:for-each>'),
'varrvt'=>$E('<xsl:for-each select="//item"><xsl:variable name="v"><xsl:value-of select="name"/>x</xsl:variable><xsl:value-of select="$v"/></xsl:for-each>'),
'call'=>$E('<xsl:for-each select="//item"><xsl:call-template name="t"><xsl:with-param name="a" select="name"/></xsl:call-template></xsl:for-each>','<xsl:template name="t"><xsl:param name="a"/><xsl:param name="b" select="1"/><xsl:value-of select="$a"/><xsl:value-of select="$b"/></xsl:template>'),
'recurse'=>$E('<xsl:call-template name="t"><xsl:with-param name="a" select="count(//item)"/></xsl:call-template>','<xsl:template name="t"><xsl:param name="a"/><xsl:if test="$a &gt; 0">x<xsl:call-template name="t"><xsl:with-param name="a" select="$a - 1"/></xsl:call-template></xsl:if></xsl:template>'),
'copyof'=>$E('<xsl:copy-of select="//item"/>'),
'copyofeach'=>$E('<xsl:for-each select="//item"><xsl:copy-of select="*"/></xsl:for-each>'),
'element'=>$E('<xsl:for-each select="//item"><xsl:element name="k{@id}"><xsl:attribute name="z">1</xsl:attribute></xsl:element></xsl:for-each>'),
'elementns'=>$E('<xsl:for-each select="//item"><xsl:element name="k" namespace="urn:z{@id}"/></xsl:for-each>'),
'key'=>$E('<xsl:for-each select="//item"><xsl:value-of select="key(\'k\',@id)/name"/></xsl:for-each>','<xsl:key name="k" match="item" use="@id"/>'),
'keygrp'=>$E('<xsl:for-each select="//item[generate-id()=generate-id(key(\'k\',cat)[1])]"><g><xsl:for-each select="key(\'k\',cat)"><xsl:value-of select="name"/></xsl:for-each></g></xsl:for-each>','<xsl:key name="k" match="item" use="cat"/>'),
'sort'=>$E('<xsl:for-each select="//item"><xsl:sort select="name"/><xsl:value-of select="name"/></xsl:for-each>'),
'sortnum'=>$E('<xsl:for-each select="//item"><xsl:sort select="price" data-type="number" order="descending"/><xsl:value-of select="name"/></xsl:for-each>'),
'apply'=>$E('<xsl:apply-templates select="//item"/>','<xsl:template match="item"><xsl:apply-templates/></xsl:template><xsl:template match="name|price">z</xsl:template><xsl:template match="cat[.=\'c1\']">y</xsl:template>'),
'builtin'=>$E('<xsl:apply-templates select="//item"/>'),
'identity'=>'<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:template match="@*|node()"><xsl:copy><xsl:apply-templates select="@*|node()"/></xsl:copy></xsl:template></xsl:stylesheet>',
'fmt'=>$E('<xsl:for-each select="//item"><xsl:value-of select="format-number(price,\'#,##0.00\')"/></xsl:for-each>'),
'str'=>$E('<xsl:for-each select="//item"><xsl:value-of select="concat(substring(name,1,3),translate(cat,\'c\',\'d\'),string-length(name))"/></xsl:for-each>'),
'sib'=>$E('<xsl:for-each select="//item"><xsl:value-of select="count(preceding-sibling::item)"/></xsl:for-each>'),
'sum'=>$E('<xsl:value-of select="sum(//price)"/><xsl:value-of select="count(//item[price &gt; 5])"/>'),
'php'=>$E('<xsl:for-each select="//item"><xsl:value-of select="php:function(\'strrev\',string(name))"/></xsl:for-each>'),
'nodeset'=>$E('<xsl:variable name="t"><xsl:for-each select="//item"><b><xsl:value-of select="name"/></b></xsl:for-each></xsl:variable><xsl:for-each select="exsl:node-set($t)/b"><xsl:value-of select="."/></xsl:for-each>'),
'choose'=>$E('<xsl:for-each select="//item"><xsl:choose><xsl:when test="cat=\'c1\'">1</xsl:when><xsl:when test="cat=\'c2\'">2</xsl:when><xsl:otherwise>3</xsl:otherwise></xsl:choose></xsl:for-each>'),
'attrset'=>$E('<xsl:for-each select="//item"><b xsl:use-attribute-sets="s"/></xsl:for-each>','<xsl:attribute-set name="s"><xsl:attribute name="a">1</xsl:attribute><xsl:attribute name="b"><xsl:value-of select="@id"/></xsl:attribute></xsl:attribute-set>'),
'comment'=>$E('<xsl:for-each select="//item"><xsl:comment>abc</xsl:comment><xsl:processing-instruction name="x">y</xsl:processing-instruction></xsl:for-each>'),
];
foreach ($T as $k => $v) { $s = new DOMDocument; $s->loadXML($v); $p = new XSLTProcessor; $p->registerPHPFunctions(); $p->importStylesheet($s); $a = $p->transformToXml($x); echo $k, ': ', $a, $a === $p->transformToXml($x) ? '' : "not the same twice\n"; }
$x=new DOMDocument; $x->loadXML('<items><item id="0"><cat>a</cat></item><item id="1"><cat>b</cat></item><item id="2"><cat>a</cat></item></items>');
$H='<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:output omit-xml-declaration="yes"/><xsl:key name="k" match="item" use="cat"/><xsl:template match="/"><r>';
foreach([
'<xsl:for-each select="//item[generate-id()=generate-id(key(\'k\',cat)[1])]"><g/></xsl:for-each>',
'<xsl:for-each select="//item[generate-id(.)=generate-id(key(\'k\',cat)[1])]"><g/></xsl:for-each>',
'<xsl:for-each select="//item"><xsl:value-of select="generate-id()=generate-id(key(\'k\',cat)[1])"/>,</xsl:for-each>',
'<xsl:for-each select="//item[count(.|key(\'k\',cat)[1])=1]"><g/></xsl:for-each>',
'<xsl:value-of select="count(//item[key(\'k\',cat)])"/>',
'<xsl:value-of select="count(//item[generate-id()=generate-id()])"/>',
'<xsl:value-of select="count(//item[generate-id()=generate-id(.)])"/>',
'<xsl:value-of select="count(//item[generate-id()=generate-id(//item[1])])"/>',
'<xsl:value-of select="count(//item[1.4])"/>',
'<xsl:value-of select="count(//item[cat][last()])"/>',
'<xsl:value-of select="concat(\'[\',normalize-space(\'&#160; a &#12288; b \'),\']\')"/>',
] as $b){ $s=new DOMDocument; $s->loadXML($H.$b.'</r></xsl:template></xsl:stylesheet>'); $p=new XSLTProcessor; $p->importStylesheet($s); echo trim($p->transformToXML($x)),"\n"; }
echo "-- the processor\n";
$H = '<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:php="http://php.net/xsl" exclude-result-prefixes="php"><xsl:output omit-xml-declaration="yes"/>';
$x = new DOMDocument; $x->loadXML('<r a="1"><i>one</i><i>two</i><i>three</i></r>');
$s = new DOMDocument; $s->loadXML($H . '<xsl:param name="p" select="\'default\'"/><xsl:param name="q">rtf</xsl:param><xsl:template match="/"><o p="{$p}" q="{$q}"><xsl:apply-templates select="r/i"><xsl:sort select="." order="descending"/></xsl:apply-templates></o></xsl:template><xsl:template match="i"><xsl:value-of select="concat(position(), \'/\', last(), \':\', ., \' \')"/></xsl:template></xsl:stylesheet>');
$p = new XSLTProcessor; $p->importStylesheet($s); echo $p->transformToXml($x);
$p->setParameter('', 'p', 'it\'s "set"'); $p->setParameter('', ['q' => 'also']); echo $p->transformToXml($x); var_dump($p->getParameter('', 'p'), $p->removeParameter('', 'p'), $p->getParameter('', 'p')); echo $p->transformToXml($x);
$s->documentElement->firstChild->nextSibling->setAttribute('select', "'changed later'"); echo $p->transformToXml($x); $p->importStylesheet($s); echo $p->transformToXml($x);
$d = $p->transformToDoc($x); echo get_class($d), ' ', $d->documentElement->nodeName, ' ', $d->documentElement->getAttribute('p'), "\n"; unset($s, $p); echo $d->saveXML($d->documentElement), "\n";
function seen($n) { static $c = 0; $c++; if (is_array($n)) { $r = []; foreach ($n as $e) $r[] = $e->nodeName . '=' . $e->textContent; return $c . implode(',', $r); } return $c . gettype($n) . var_export($n, true); }
function node($n) { return $n[0]->ownerDocument->createElement('new', 'made'); }
function fails() { throw new LogicException('from the function'); }
$s = new DOMDocument; $s->loadXML($H . '<xsl:template match="/"><o><xsl:value-of select="php:function(\'seen\', r/i)"/>;<xsl:value-of select="php:function(\'seen\', string(r/@a), 1)"/>;<xsl:value-of select="php:functionString(\'seen\', r/i)"/>;<xsl:value-of select="php:function(\'seen\', count(r/i) = 3)"/>;<xsl:copy-of select="php:function(\'node\', r/i)"/>;<xsl:for-each select="r/i[php:function(\'strlen\', string(.)) &gt; 3]"><xsl:value-of select="."/></xsl:for-each></o></xsl:template></xsl:stylesheet>');
$p = new XSLTProcessor; $p->registerPHPFunctions(); $p->importStylesheet($s); echo $p->transformToXml($x);
$s = new DOMDocument; $s->loadXML($H . '<xsl:template match="/"><o><xsl:value-of select="php:function(\'fails\')"/>after</o></xsl:template></xsl:stylesheet>');
$p->importStylesheet($s); try { var_dump($p->transformToXml($x)); } catch (Throwable $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
