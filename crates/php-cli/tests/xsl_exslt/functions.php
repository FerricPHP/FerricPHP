<?php
// Functions of EXSLT's modules: libexslt's own names, results and refusals.
set_error_handler(function ($no, $msg) {
    echo '  ', trim(preg_replace('/^\S+\(\): |file \S+ /', '', $msg)), "\n";
    return true;
});
function run(string $body, string $xml = '<r><v>3</v><v>10</v><s>b</s><s>a</s><s>b</s></r>'): void
{
    $sheet = new DOMDocument;
    $sheet->loadXML("<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:exsl='http://exslt.org/common' xmlns:math='http://exslt.org/math' xmlns:set='http://exslt.org/sets' xmlns:str='http://exslt.org/strings' xmlns:date='http://exslt.org/dates-and-times' xmlns:dyn='http://exslt.org/dynamic' xmlns:func='http://exslt.org/functions' xmlns:crypto='http://exslt.org/crypto' xmlns:my='urn:my' extension-element-prefixes='func' exclude-result-prefixes='exsl math set str date dyn crypto my'><xsl:output omit-xml-declaration='yes'/>$body</xsl:stylesheet>");
    $source = new DOMDocument;
    $source->loadXML($xml);
    $processor = new XSLTProcessor;
    if ($processor->importStylesheet($sheet)) {
        echo trim((string) $processor->transformToXml($source)), "\n";
    }
}
foreach ([
    'math:max(//v)', 'math:max(//v|//s)', 'math:highest(//v)', "math:min('5')", 'math:power(2, 10)', "math:constant('PI', 5)",
    'set:distinct(//s)', 'set:difference(//s, //s[1])', 'set:has-same-node(//s, //v)', 'set:leading(//v|//s, //s[1])',
    "str:tokenize('a b,c', ' ,')", "str:split('a, b, c', ', ')", "str:split('añb', 'ñ')", "str:padding(5, 'ab')", "str:align('ab', '-----', 'center')", "str:encode-uri('a b/é', true())",
    "date:difference('2000-01-31', '2001-03-01')", "date:add('2004-02-29', 'P1Y')", "date:add('2001-01-01Z', '-P1D')", "date:week-in-month('2026-12-28')", "date:year('2001-13-01')", "date:sum(//none)", "date:seconds('1970-01-02')",
    "dyn:map(//v, '. * 2')", "dyn:map(//s, 'position()')", "dyn:evaluate('count(//v) + 1')", "dyn:evaluate('(')",
    "crypto:md5('abc')", "crypto:sha1('abc')", "crypto:rc4_decrypt('key', crypto:rc4_encrypt('key', 'text'))",
    "3 < //v", "//v != 3", "0 div 0 <= 1",
] as $expression) {
    echo $expression, "\n";
    run('<xsl:template match="/"><o><xsl:copy-of select="' . htmlspecialchars($expression) . '"/></o></xsl:template>');
}
foreach ([
    'by select' => ["<func:function name='my:sum'><xsl:param name='a'/><xsl:param name='b' select='1'/><func:result select='\$a + \$b'/></func:function>", 'my:sum(2), my:sum(2, 3)'],
    'recursion' => ["<func:function name='my:f'><xsl:param name='n'/><xsl:choose><xsl:when test='\$n &lt; 2'><func:result select='1'/></xsl:when><xsl:otherwise><func:result select='\$n * my:f(\$n - 1)'/></xsl:otherwise></xsl:choose></func:function>", 'my:f(5)'],
    'content' => ["<func:function name='my:c'><func:result><b>x</b>y</func:result></func:function>", 'my:c()'],
    'too many' => ["<func:function name='my:c'><func:result select='1'/></func:function>", 'my:c(1)'],
    'two results' => ["<func:function name='my:c'><func:result select='1'/></func:function><func:function name='my:e'><xsl:for-each select='//v'><func:result select='.'/></xsl:for-each></func:function>", 'my:e()'],
    'writes' => ["<func:function name='my:c'>text<func:result select='1'/></func:function>", 'my:c()'],
] as $name => [$function, $calls]) {
    echo $name, "\n";
    $body = '';
    foreach (preg_split('/, (?=my:)/', $calls) as $call) {
        $body .= "<xsl:copy-of select='$call'/>;";
    }
    run("$function<xsl:template match='/'><o>$body</o></xsl:template>");
}
