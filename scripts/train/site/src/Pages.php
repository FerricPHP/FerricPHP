<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Pages
{
    protected string $title = 'home';

    public function __construct(private readonly View $view, private readonly Articles $articles, private readonly Config $config, private readonly Events $events, private readonly Translator $translator)
    {
        $view->share(['menu' => $config['menu'], 'debug' => $config->debug, 'role' => 'editor']);
    }

    public function home(Request $request): string
    {
        $rows = [
            'name' => $this->config->name,
            'greeting' => $this->translator->get('greeting', ['Ada', 3]),
            'items' => $this->translator->choice('items', $request->integer('items', 2, 0, 9)),
            'path' => $request->path,
            'none' => $this->config['paths.none'] ?? null,
            'states' => State::labels(),
            'has' => isset($this->config['paths.lang'], $this->config->menu),
            'time' => 12.3456,
        ];
        return $this->view->render('list', ['rows' => $rows, 'here' => '/'] + compact('request') + ['title' => $this->title]);
    }

    public function articles(Request $request): Response
    {
        $page = $request->integer('page', 1, 1, 9);
        $tag = $request->input('tag');
        [$articles, $last] = $this->articles->page($page, $this->config->get('per_page', 10), (string) $request->input('sort', 'written'), $tag);
        if ($request->wantsJson()) {
            return Response::json(['page' => $page, 'last' => $last, 'articles' => $articles]);
        }
        $request->session->set('last_page', $page);
        $tags = $this->articles->tags();
        $title = $tag ? "Articles about $tag" : 'Articles';
        $messages = $request->session->flashed();
        return new Response($this->view->render('articles', compact('articles', 'last', 'page', 'tags', 'title', 'messages', 'request') + ['here' => '/articles', 'kind' => 'list']));
    }

    public function article(Request $request, string $slug): Response
    {
        $article = $this->articles->find($slug);
        $article->author ??= new Author(0, 'unknown');
        $seen = $request->session->get('seen', []);
        $seen[$article->id] = ($seen[$article->id] ?? 0) + 1;
        if (count($seen) > 5) {
            array_shift($seen);
        }
        $request->session->set('seen', $seen);
        $body = $this->events->fire('body', $article->text);
        $response = new Response($this->view->render('article', ['article' => $article, 'body' => $body, 'title' => $article->title]));
        return $response->cookie('seen', implode('.', array_keys($seen)), 30)->header('Last-Modified', gmdate('D, d M Y H:i:s', $article->written->getTimestamp()) . ' GMT');
    }

    public function contact(Request $request): Response
    {
        $fields = ['name' => ['label' => 'Name', 'type' => 'input'], 'email' => ['label' => 'Email', 'type' => 'email'], 'topic' => ['label' => 'Topic', 'type' => 'choice'], 'text' => ['label' => 'Text', 'type' => 'text']];
        $values = $errors = [];
        if ($request->method === 'POST') {
            $values = array_map('trim', array_map(strval(...), $request->only(...array_keys($fields))));
            $validator = new Validator($this->translator, ['name' => 'required|min:3', 'email' => ['required', 'email'], 'text' => 'min:10', 'topic' => fn (mixed $v): ?string => is_numeric($v) ? null : 'errors.required']);
            $errors = $validator->check($values);
            if (!$errors) {
                $request->session->flash("Thank you, {$values['name']}");
                $line = [date('Y-m-d'), ...array_values($values)];
                $file = fopen(TRAIN_WORK . '/contact.csv', 'c+');
                if ($file !== false && flock($file, LOCK_EX)) {
                    fseek($file, 0, fstat($file)['size'] > 20000 ? SEEK_SET : SEEK_END);
                    fputcsv($file, $line, ',', '"', '');
                    fflush($file);
                    flock($file, LOCK_UN);
                }
                fclose($file);
                return Response::redirect('/articles');
            }
        }
        $choices = ['1' => 'A question', '2' => 'An error', '3' => 'Something else'];
        return new Response($this->view->render('contact', ['title' => 'Contact', 'token' => $request->session->token(), ...compact('fields', 'values', 'errors', 'choices', 'request')]), $errors ? 422 : 200);
    }
}
