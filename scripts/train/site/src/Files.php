<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

/** Files, streams, documents. */
final class Files
{
    public function show(Request $request): Response
    {
        $folder = TRAIN_WORK . '/files' . getmypid();
        is_dir($folder) || mkdir($folder, 0o755, true);
        try {
            return Response::json(['plain' => $this->plain($folder), 'tables' => $this->tables($folder), 'xml' => extension_loaded('dom') ? $this->xml($folder) : null]);
        } finally {
            foreach (new \FilesystemIterator($folder, \FilesystemIterator::SKIP_DOTS) as $file) {
                unlink($file->getPathname());
            }
            rmdir($folder);
        }
    }

    private function plain(string $folder): array
    {
        $file = "$folder/a.txt";
        file_put_contents($file, "one\ntwo\nthree\n");
        file_put_contents($file, "four\n", FILE_APPEND);
        $lines = file($file, FILE_IGNORE_NEW_LINES | FILE_SKIP_EMPTY_LINES);
        $handle = fopen($file, 'r+b');
        $first = fgets($handle);
        fseek($handle, 4);
        $some = fread($handle, 3);
        while (!feof($handle)) {
            $line = fgets($handle, 1024);
        }
        rewind($handle);
        ftruncate($handle, 20);
        $rest = stream_get_contents($handle);
        fclose($handle);
        copy($file, "$folder/b.txt");
        rename("$folder/b.txt", "$folder/c.txt");
        clearstatcache();
        $memory = fopen('php://temp', 'w+');
        fwrite($memory, strrev($rest));
        rewind($memory);
        $memoryText = fgetc($memory) . stream_get_line($memory, 100, "\n");
        fclose($memory);
        return [$lines, $first, $some, strlen($rest), $memoryText, filesize($file), is_file($file), is_dir($folder), is_writable($file), filemtime($file) > 0, pathinfo('/a/b.tar.gz'), basename($file, '.txt'), dirname($file, 2) !== '', realpath("$folder/./c.txt") === "$folder/c.txt", array_diff(scandir($folder), ['.', '..']), count(glob("$folder/*.txt")), md5_file($file), fnmatch('*.txt', 'a.txt'), substr(sprintf('%o', fileperms($file)), -4), @file_get_contents("$folder/none")];
    }

    private function tables(string $folder): array
    {
        $handle = fopen("$folder/t.csv", 'w');
        foreach ([['id', 'name'], [1, 'with "quotes"'], [2, "two\nlines"], [3, 'a,b']] as $row) {
            fputcsv($handle, $row, ',', '"', '');
        }
        fclose($handle);
        $rows = [];
        $handle = fopen("$folder/t.csv", 'r');
        $names = fgetcsv($handle, null, ',', '"', '');
        while (($row = fgetcsv($handle, null, ',', '"', '')) !== false) {
            $rows[] = array_combine($names, $row);
        }
        fclose($handle);
        file_put_contents("$folder/t.ini", "[one]\na = 1\nb = \"x y\"\n[two]\nlist[] = 1\nlist[] = 2\nkept = yes\n");
        $file = new \SplFileObject("$folder/t.csv");
        $count = 0;
        foreach ($file as $line) {
            $count += strlen((string) $line);
        }
        return [$rows, parse_ini_file("$folder/t.ini", true, INI_SCANNER_TYPED), str_getcsv('a,"b ""c""",d', ',', '"', ''), $count];
    }

    private function xml(string $folder): array
    {
        $document = new \DOMDocument('1.0', 'UTF-8');
        $document->formatOutput = true;
        $root = $document->appendChild($document->createElement('list'));
        foreach (['one' => 1, 'two' => 2, 'three' => 3] as $name => $value) {
            $item = $document->createElement('item', $name);
            $item->setAttribute('value', (string) $value);
            $root->appendChild($item);
        }
        $text = $document->saveXML();
        $path = new \DOMXPath($document);
        $found = [];
        foreach ($path->query('//item[@value > 1]') as $node) {
            $found[$node->getAttribute('value')] = $node->textContent;
        }
        $html = new \DOMDocument();
        @$html->loadHTML('<div><p class="a">Hi <b>you</b></p><ul><li>1<li>2</ul></div>');
        foreach ($html->getElementsByTagName('li') as $li) {
            $found[] = trim($li->nodeValue);
        }
        $simple = simplexml_load_string($text);
        foreach ($simple->item as $item) {
            $found[(string) $item] = (int) $item['value'];
        }
        $simple->addChild('item', 'four')->addAttribute('value', '4');
        $writer = new \XMLWriter();
        $writer->openMemory();
        $writer->startDocument('1.0', 'UTF-8');
        $writer->startElement('feed');
        foreach ($found as $name => $value) {
            $writer->startElement('entry');
            $writer->writeAttribute('name', (string) $name);
            $writer->text((string) $value);
            $writer->endElement();
        }
        $writer->endElement();
        $feed = $writer->outputMemory();
        $reader = \XMLReader::XML($feed);
        $names = [];
        while ($reader->read()) {
            if ($reader->nodeType === \XMLReader::ELEMENT && $reader->name === 'entry') {
                $names[] = $reader->getAttribute('name') . '=' . $reader->readString();
            }
        }
        $reader->close();
        $depth = 0;
        $parser = xml_parser_create();
        xml_set_element_handler($parser, function ($p, string $name, array $attributes) use (&$depth): void { $depth++; }, function ($p, string $name) use (&$depth): void { $depth += 100; });
        xml_parse($parser, $feed, true);
        return [$text, $found, $names, $depth, $simple->count(), count($simple->xpath('//item'))];
    }
}
