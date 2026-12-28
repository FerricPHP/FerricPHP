<?php
// documents written to files that can't be opened, then to one that can, in encodings that need a converter
$dir = $argv[1]; $bad = "$dir/none/x.xml"; $only = $argv[2] ?? null;
$xml = fn($e) => "<?xml version='1.0' encoding='" . ($e === 'UTF-16' ? 'UTF-8' : $e) . "'?><a>x</a>";
$doc = function ($e) use ($xml) { $d = new DOMDocument; $d->loadXML($xml($e)); $d->encoding = $e; return $d; };
$html = function ($e) { $d = new DOMDocument; @$d->loadHTML("<meta charset='$e'><p>x"); return $d; };
$ops = [
    'new' => fn($e) => @(new DOMDocument('1.0', $e))->save('%00'),
    'save' => fn($e) => @$doc($e)->save($bad),
    'saveHTMLFile' => fn($e) => @$doc($e)->saveHTMLFile($bad),
    'html' => fn($e) => @$html($e)->saveHTMLFile($bad),
    'asXML' => fn($e) => @simplexml_load_string($xml($e))->asXML($bad),
    'saveXmlFile' => fn($e) => @Dom\XMLDocument::createFromString($xml($e))->saveXmlFile($bad),
    'openUri' => fn($e) => @(new XMLWriter)->openUri($bad),
    'good' => fn($e) => [$doc($e)->save("$dir/a.xml"), md5_file("$dir/a.xml")],
    'good asXML' => fn($e) => [simplexml_load_string($xml($e))->asXML("$dir/b.xml"), md5_file("$dir/b.xml")],
    'good html' => fn($e) => $html($e)->saveHTMLFile("$dir/c.html") > 0,
    'encoding' => function ($e) use ($doc) { $d = $doc($e); $d->encoding = 'EUC-JP'; $d->encoding = $e; return [$d->encoding, md5($d->saveXML())]; },
];
foreach (['Shift-JIS', 'ISO-8859-1', 'EUC-JP', 'UTF-16', 'UTF-8', 'US-ASCII'] as $e)
    foreach ($ops as $name => $op) {
        if ($only !== null && $only !== "$e $name") continue;
        for ($i = 0; $i < ($only === null ? 3 : 1); $i++) $r = $op($e);
        echo "$e $name ", json_encode($r), "\n";
    }
