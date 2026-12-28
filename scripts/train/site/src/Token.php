<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Token
{
    public function check(Request $request, callable $next): Response
    {
        $token = $request->session->token();
        if ($request->method === 'POST' && !hash_equals($token, (string) $request->input('token', $token))) {
            $request->session->flash('The form is too old', 'error');
            return Response::redirect($request->path);
        }
        return $next($request);
    }
}
