<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Api
{
    public function __invoke(Request $request, string $type): Response
    {
        $data = match ($type) {
            'articles' => array_map(static fn (Article $a): array => ['title' => (string) $a, 'state' => $a->state->label()], array_slice((new Articles())->all(), 0, 10)),
            'numbers' => ['int' => 1, 'float' => 0.1 + 0.2, 'big' => 1.5e30, 'list' => range(1, 50), 'none' => null, 'text' => "ünï \"quoted\" /\n\u{1F600}", 'empty' => new \stdClass()],
            'echo' => ['input' => $request->only('a', 'b', 'list'), 'json' => $request->wantsJson(), 'self' => $request->url(['a' => null, 'c' => 3])],
            default => throw new NotFound("Nothing of the type $type"),
        };
        $json = json_encode($data, JSON_PRESERVE_ZERO_FRACTION | JSON_HEX_TAG);
        $again = json_decode($json);
        $assoc = json_decode($json, true, flags: JSON_THROW_ON_ERROR);
        try {
            json_decode('{"broken": ', false, 8, JSON_THROW_ON_ERROR);
        } catch (\JsonException $e) {
            $assoc['error'] = $e->getMessage();
        }
        return Response::json(['data' => $again, 'count' => count($assoc), 'copy' => $assoc]);
    }
}
