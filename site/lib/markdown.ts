// Markdown to HTML for the site's pages (Design 134, decisions 1, 2 and 7).
import MarkdownIt, { type Token } from 'markdown-it';
import { example, exampleRelease } from './examples';
import { escapeHtml, highlight } from './highlight';
import { readRepo } from './repo';
import { slugify } from './utils';

export type Heading = { level: number; id: string; text: string };
export type Rendered = { html: string; title: string; headings: Heading[]; text: string };

type Options = {
  /** Repository path of the Markdown file, for example docs/guides/MODULES.md. */
  source: string;
  /** Maps a relative link target (resolved to a repository path) to a site address, or undefined. */
  link?: (repoPath: string) => string | undefined;
};

const CAPTIONS: { [status: string]: string } = {
  run: 'Compiled and run',
  checked: 'Compiled',
  illustrative: 'Illustrative: not compiled',
};

function caption(status: string, source: string | null, packageFiles: string[] | undefined): string {
  const build = process.env.RAVA_SITE_PREVIEW === '1' ? 'development build based on' : 'release';
  const parts = [`<span>${CAPTIONS[status]}${status === 'illustrative' ? '' : ` on ${build} ${escapeHtml(exampleRelease)}`}</span>`];
  if (source) parts.push(`<span><code>${escapeHtml(source)}</code></span>`);
  const others = (packageFiles ?? []).filter((file) => file !== source);
  if (others.length) parts.push(`<span>in one package with ${others.map((file) => `<code>${escapeHtml(file)}</code>`).join(', ')}</span>`);
  return `<div class="example-caption">${parts.join('')}</div>`;
}

function exampleFigure(key: string, language: string, code: string): string {
  const result = example(key);
  let out = `<figure class="example">${caption(result.status, result.source, result.package)}<pre><code class="language-${language}">${highlight(language, code)}</code></pre>`;
  if (result.kind === 'file' && result.source?.endsWith('/rava.toml')) {
    for (const file of result.package ?? []) {
      const source = resolveRepoPath(result.source, file);
      out += `<div class="example-caption"><code>${escapeHtml(file)}</code></div><pre><code class="language-rava">${highlight('rava', readRepo(source))}</code></pre>`;
    }
  }
  if (result.status === 'run' && result.stdout !== undefined && result.stdout.trim() !== '') {
    out += `<div class="example-output" role="note" aria-label="Output">${escapeHtml(result.stdout.replace(/\n$/, ''))}</div>`;
  }
  return out + '</figure>';
}

function resolveRepoPath(from: string, target: string): string {
  const parts = from.split('/').slice(0, -1);
  for (const part of target.split('/')) {
    if (part === '..') parts.pop();
    else if (part !== '.') parts.push(part);
  }
  return parts.join('/');
}

export function render(markdown: string, options: Options): Rendered {
  const md = new MarkdownIt({ html: false, linkify: false, typographer: false });
  const headings: Heading[] = [];
  const used = new Map<string, number>();
  let ravaIndex = 0;
  let unresolved = 0;

  md.renderer.rules.fence = (tokens, index) => {
    const token = tokens[index];
    const words = token.info.trim().split(/\s+/).filter(Boolean);
    const language = words[0] ?? '';
    if (language === 'rava') {
      const key = `${options.source}#${ravaIndex}`;
      ravaIndex += 1;
      return exampleFigure(key, 'rava', token.content);
    }
    if (language === 'example') {
      // Produced from an <!-- example: PATH --> directive below.
      const target = token.content.trim();
      return exampleFigure(`file:${target}`, target.endsWith('.toml') ? 'toml' : 'rava', readRepo(target));
    }
    return `<pre><code${language ? ` class="language-${escapeHtml(language)}"` : ''}>${highlight(language, token.content)}</code></pre>`;
  };

  md.renderer.rules.heading_open = (tokens, index) => {
    const token = tokens[index];
    const text = tokens[index + 1].children?.map((child) => child.content).join('') ?? '';
    let id = slugify(text);
    const seen = used.get(id) ?? 0;
    used.set(id, seen + 1);
    if (seen > 0) id = `${id}-${seen}`;
    headings.push({ level: Number(token.tag.slice(1)), id, text });
    return `<${token.tag} id="${id}">`;
  };

  const defaultLinkOpen = md.renderer.rules.link_open ?? ((tokens: Token[], index: number, opts: unknown, _env: unknown, self: { renderToken(t: Token[], i: number, o: unknown): string }) => self.renderToken(tokens, index, opts));
  md.renderer.rules.link_open = (tokens, index, opts, env, self) => {
    const token = tokens[index];
    const href = token.attrGet('href') ?? '';
    if (/^(https?:|mailto:|#|\/)/.test(href)) return defaultLinkOpen(tokens, index, opts, env, self);
    const [pathPart, anchor] = href.split('#');
    const mapped = pathPart ? options.link?.(resolveRepoPath(options.source, pathPart)) : undefined;
    if (mapped === undefined) {
      // A link into the repository that has no page: keep the words, drop the link.
      unresolved += 1;
      token.attrSet('data-unlinked', href);
      token.attrs = token.attrs?.filter(([name]) => name !== 'href') ?? null;
      return '<span class="unlinked">';
    }
    token.attrSet('href', mapped + (anchor ? `#${anchor}` : ''));
    return defaultLinkOpen(tokens, index, opts, env, self);
  };
  md.renderer.rules.link_close = (tokens, index, opts, _env, self) => {
    // Find the matching open token to know whether it was unlinked.
    for (let cursor = index - 1; cursor >= 0; cursor -= 1) {
      if (tokens[cursor].type === 'link_open') return tokens[cursor].attrGet('data-unlinked') !== null ? '</span>' : self.renderToken(tokens, index, opts);
    }
    return self.renderToken(tokens, index, opts);
  };

  // <!-- example: PATH --> lines become a fence handled above.
  const text = markdown.replaceAll('{{release}}', exampleRelease).replace(/^<!--\s*example:\s*(\S+)\s*-->[ \t]*$/gm, (_match, target) => '```example\n' + target + '\n```');

  const html = md.render(text);
  const title = headings.find((heading) => heading.level === 1)?.text ?? options.source;
  const plain = html
    .replace(/<pre[\s\S]*?<\/pre>/g, ' ')
    .replace(/<[^>]+>/g, ' ')
    .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, '&')
    .replace(/\s+/g, ' ')
    .trim();
  if (unresolved > 0) process.stdout.write(`markdown: ${options.source}: ${unresolved} links into the repository have no page and are shown as text\n`);
  return { html, title, headings, text: plain };
}

/** Inline Markdown (code spans, emphasis, links to anchors) for short library text. */
export function renderInline(text: string): string {
  const md = new MarkdownIt({ html: false, linkify: false, typographer: false });
  return md.renderInline(text);
}
