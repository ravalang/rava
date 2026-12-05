#!/usr/bin/env python3
"""Build the site and check it (Design 134, decision 10).

  site_check.py [--rava PATH] [--tree-sitter PATH] [--server PATH] [--online] [--skip-build]

The build installs the pinned npm packages (`npm ci`, offline unless --online), checks the
examples, writes the library reference, compiles the styles and exports the pages. The checks then
read the exported folder, `site/out`:

* examples: every Rava block on a page sits in a captioned example, and no example failed;
* text without JavaScript: the text of every indexed page, and every library function, is in the
  page's HTML itself;
* versions: the build's release and language have their pages, `versions.json` names the latest,
  and every page of a release candidate says so;
* server: the Rust server serves the folder, redirects `latest`, answers search with and without
  JavaScript, serves the installer, sets no cookie before a choice and records usage.

It prints a JSON report and exits 1 if any check found a problem.
"""
import argparse
import html
import http.client
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
SITE = ROOT / 'site'

CODE = re.compile(r'<code class="language-rava">')
FIGURE = re.compile(r'<figure class="example">(.*?)</figure>', re.S)
CAPTIONS = ('Compiled', 'Illustrative: not compiled')


def pages(out):
    return sorted(path for path in out.rglob('*.html') if '_next' not in path.parts)


def visible_text(page_html):
    page_html = re.sub(r'<(script|style)\b.*?</\1>', ' ', page_html, flags=re.S)
    return ' '.join(html.unescape(re.sub(r'<[^>]+>', ' ', page_html)).split())


def page_for(out, url):
    path = out / url.split('#')[0].strip('/') / 'index.html'
    return path if url.strip('/') else out / 'index.html'


def check_examples(out):
    problems = []
    for page in pages(out):
        text = page.read_text(encoding='utf-8')
        figures = FIGURE.findall(text)
        inside = sum(len(CODE.findall(figure)) for figure in figures)
        total = len(CODE.findall(text))
        if total != inside:
            problems.append(f'{page.relative_to(out)}: {total - inside} Rava block(s) outside a captioned example')
        for figure in figures:
            if CODE.search(figure) and not any(caption in figure for caption in CAPTIONS):
                problems.append(f'{page.relative_to(out)}: an example without a caption')
    generated = SITE / 'generated/examples.json'
    if generated.exists():
        failed = [key for key, value in json.loads(generated.read_text())['examples'].items() if value['status'] == 'failed']
        problems.extend(f'example failed: {key}' for key in failed)
    return problems


def in_order(words, page_words):
    """Whether every word of `words` occurs in `page_words`, in the same order."""
    position = iter(page_words)
    return all(word in position for word in words)


def check_text_without_javascript(out):
    problems = []
    index = json.loads((out / 'search-index.json').read_text(encoding='utf-8'))
    cache = {}
    for entry in index['entries']:
        page = page_for(out, entry['url'])
        if not page.is_file():
            problems.append(f"{entry['url']}: no page")
            continue
        if page not in cache:
            cache[page] = (page.read_text(encoding='utf-8'), None)
            cache[page] = (cache[page][0], visible_text(cache[page][0]))
        source, text = cache[page]
        if '#' in entry['url']:
            anchor = entry['url'].split('#', 1)[1]
            if f'id="{anchor}"' not in source:
                problems.append(f"{entry['url']}: its heading is not in the HTML")
            continue
        if entry['section'] == 'Library':
            continue
        if entry['title'] not in text:
            problems.append(f"{entry['url']}: the title is not in the HTML text")
        # The contents list and the code blocks add words to the page, so the page's text is
        # compared word by word, in order, rather than as one piece.
        if not in_order(entry['text'].split(), text.split()):
            problems.append(f"{entry['url']}: the page text is not in the HTML")
    return problems


def check_versions(out, release=None):
    problems = []
    versions = json.loads((out / 'versions.json').read_text())
    latest = versions['latest']
    release = release or latest['release']
    known = {entry['version']: entry for entry in versions['releases']}
    if release not in known:
        return [f'versions.json does not list the release {release}']
    for needed in (f'docs/{release}/index.html', f'docs/{release}/library/index.html', f"spec/{known[release]['language']}/index.html"):
        if not (out / needed).is_file():
            problems.append(f'missing page {needed}')
    if known[latest['release']]['candidate']:
        for page in pages(out):
            if page.name != '404.html' and 'Release candidate' not in page.read_text(encoding='utf-8'):
                problems.append(f'{page.relative_to(out)}: a release candidate page without its label')
    return problems


class Server:
    """The site server binary on an ephemeral port, serving `out` with a temporary usage folder."""

    def __init__(self, binary, out):
        self.usage = tempfile.TemporaryDirectory(prefix='rava-site-usage-')
        self.process = subprocess.Popen([str(binary), 'serve', '--site', str(out), '--usage', self.usage.name, '--listen', '127.0.0.1:0'],
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        line = self.process.stdout.readline()
        match = re.search(r'listening on 127\.0\.0\.1:(\d+)', line)
        if not match:
            self.stop()
            raise RuntimeError(f'the server did not start: {line!r} {self.process.stderr.read()!r}')
        self.port = int(match.group(1))

    def request(self, method, path, body=None, headers=None):
        connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=20)
        connection.request(method, path, body=body, headers=headers or {})
        response = connection.getresponse()
        data = response.read().decode('utf-8', errors='replace')
        reply = (response.status, dict((k.lower(), v) for k, v in response.getheaders()), data, response.msg.get_all('Set-Cookie') or [])
        connection.close()
        return reply

    def records(self):
        deadline = time.time() + 5
        while time.time() < deadline:
            lines = [line for path in Path(self.usage.name).glob('*.jsonl') for line in path.read_text().splitlines()]
            if lines:
                return [json.loads(line) for line in lines]
            time.sleep(0.1)
        return []

    def stop(self):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
        self.usage.cleanup()


def check_server(out, binary):
    problems = []
    versions = json.loads((out / 'versions.json').read_text())['latest']
    server = Server(binary, out)
    try:
        status, headers, body, cookies = server.request('GET', '/')
        if status != 200 or 'class="consent"' not in body:
            problems.append(f'/: status {status} or no cookie banner')
        if cookies:
            problems.append('a cookie was set before any choice')
        if 'nosniff' not in headers.get('x-content-type-options', ''):
            problems.append('/: no security headers')
        for path, target in (('/docs/latest/', f"/docs/{versions['release']}/"), ('/spec/latest/', f"/spec/{versions['language']}/")):
            status, headers, _, _ = server.request('GET', path)
            if (status, headers.get('location')) != (302, target):
                problems.append(f'{path}: expected a 302 to {target}, got {status} {headers.get("location")}')
        status, _, body, _ = server.request('GET', '/api/search?q=reverse')
        results = json.loads(body)['results'] if status == 200 else []
        if not any('#reverse' in result['url'] for result in results):
            problems.append('search for "reverse" does not find the library function')
        status, _, body, _ = server.request('GET', '/search/?q=reverse')
        if status != 200 or 'result' not in body:
            problems.append('the search page gives no results without JavaScript')
        elif '<div id="search-results"><section class="results"' not in body:
            # Results anywhere else in the page do not match React's tree, and hydration removes them.
            problems.append('the search results are outside the element React leaves alone')
        status, _, body, _ = server.request('GET', '/install.sh')
        if status != 200 or not body.startswith('#!/bin/sh'):
            problems.append('/install.sh is not served')
        if server.request('GET', '/no/such/page/')[0] != 404:
            problems.append('an unknown address is not a 404')
        status, headers, _, cookies = server.request('POST', '/consent/', body='choice=accept&return=%2F', headers={'Content-Type': 'application/x-www-form-urlencoded'})
        if status != 303 or len(cookies) != 3:
            problems.append(f'accepting: status {status} with {len(cookies)} cookies')
        records = server.records()
        if not records or not all(key in records[0] for key in ('t', 'addr', 'path', 'status', 'consent', 'kind')):
            problems.append('the server wrote no usage records')
    finally:
        server.stop()
    return problems


def run(command, **options):
    print('+', ' '.join(str(part) for part in command), flush=True, file=sys.stderr)
    subprocess.run(command, check=True, **options)


def program(name):
    """A program named by a path, such as target/release/rava, made absolute so it still runs from
    the site folder and from scratch folders; a bare name such as rava is left for PATH to find."""
    return str(Path(name).resolve()) if os.sep in name or '/' in name else name


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--rava', default='rava', type=program, help='the toolchain whose release the pages show')
    parser.add_argument('--tree-sitter', type=program, help='the pinned tree-sitter binary (default: RAVA_TREE_SITTER or target/verification-tools)')
    parser.add_argument('--server', type=Path, help='the site-server binary (default: built from site/server)')
    parser.add_argument('--online', action='store_true', help='let npm download packages (CI); otherwise only the local cache is used')
    parser.add_argument('--skip-build', action='store_true', help='check the existing site/out')
    args = parser.parse_args(argv)
    environment = dict(os.environ, RAVA=args.rava, PYTHON=sys.executable)
    tree_sitter = args.tree_sitter or os.environ.get('RAVA_TREE_SITTER') or str(ROOT / 'target/verification-tools/tree-sitter')
    environment['RAVA_TREE_SITTER'] = tree_sitter
    if not args.skip_build:
        run(['npm', 'ci', '--no-audit', '--no-fund', *([] if args.online else ['--offline'])], cwd=SITE, env=environment)
        run(['sh', 'scripts/build.sh'], cwd=SITE, env=environment)
    server = args.server
    if server is None:
        run(['cargo', 'build', '--locked', *([] if args.online else ['--offline'])], cwd=SITE / 'server', env=environment)
        server = SITE / 'server/target/debug/site-server'
    out = SITE / 'out'
    report = {'examples': check_examples(out), 'text_without_javascript': check_text_without_javascript(out),
              'versions': check_versions(out), 'server': check_server(out, server)}
    report['pages'] = len(pages(out))
    report['passed'] = not any(report[name] for name in ('examples', 'text_without_javascript', 'versions', 'server'))
    print(json.dumps(report, indent=2))
    return 0 if report['passed'] else 1


if __name__ == '__main__':
    sys.exit(main())
