<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Router
{
    /** @var list<Route> */
    private array $routes = [];
    private array $static = [];
    private array $middleware = [];

    public function __construct(private readonly Container $container)
    {
    }

    public function map(array $methods, string $path, mixed $action): Route
    {
        $route = new Route($methods, $path, $action);
        if (!str_contains($path, '{')) {
            foreach ($methods as $method) {
                $this->static[$method][$path] = $route;
            }
        }
        return $this->routes[] = $route;
    }

    public function get(string $path, mixed $action): Route
    {
        return $this->map(['GET', 'HEAD'], $path, $action);
    }

    public function middleware(string $name, callable|array $middleware): void
    {
        $this->middleware[$name] = $middleware;
    }

    public function dispatch(Request $request): Response
    {
        [$route, $parameters] = $this->find($request->method, $request->path) ?? throw new NotFound("No page {$request->path}");
        $request->attributes += $parameters;
        $run = function (Request $request) use ($route, $parameters): Response {
            $result = $this->callAction($route->action, $request, $parameters);
            return $result instanceof Response ? $result : new Response((string) $result);
        };
        foreach (array_reverse($route->middleware()) as $name) {
            $before = $this->middleware[$name];
            if (is_array($before) && is_string($before[0])) {
                $before[0] = $this->container->get($before[0]);
            }
            $run = static fn (Request $request): Response => $before($request, $run);
        }
        return $run($request);
    }

    private function find(string $method, string $path): ?array
    {
        if (isset($this->static[$method][$path])) {
            return [$this->static[$method][$path], []];
        }
        foreach ($this->routes as $route) {
            $found = $route->match($method, $path);
            if ($found !== null) {
                return [$route, $found];
            }
        }
        return null;
    }

    private function callAction(mixed $action, Request $request, array $parameters): mixed
    {
        if (is_array($action)) {
            [$class, $method] = $action;
            return $this->container->get($class)->$method($request, ...$parameters);
        }
        if (is_string($action) && str_contains($action, '::')) {
            [$class, $method] = explode('::', $action, 2);
            return $class::$method($request, ...$parameters);
        }
        return call_user_func_array($action, [$request, ...array_values($parameters)]);
    }
}
