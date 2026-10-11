// The pages of the site and where each one comes from (Design 134, decision 1).
import { listRepo, readRepo, repoExists } from './repo';
import { render, type Rendered } from './markdown';
import { latestLanguage } from './versions';

export type Page = { slug: string; title: string; source: string; summary: string; rendered: Rendered };

const SPEC_FILES = ['SPECIFICATION', 'LIBRARY', 'STANDARD-LIBRARY'];

export function guideAddress(release: string, slug: string): string {
  return `/docs/${release}/guides/${slug}/`;
}

export function specAddress(language: string, slug: string): string {
  return `/spec/${language}/${slug}/`;
}

/** Site addresses for repository files that have pages. */
export function linkResolver(release: string, language: string): (repoPath: string) => string | undefined {
  return (repoPath) => {
    const guide = /^docs\/guides\/([A-Z0-9-]+)\.md$/.exec(repoPath);
    if (guide) return guideAddress(release, guide[1].toLowerCase());
    const spec = /^docs\/spec\/v0\.1\/([A-Z0-9-]+)\.md$/.exec(repoPath);
    if (spec && SPEC_FILES.includes(spec[1])) return specAddress(language, spec[1].toLowerCase());
    return undefined;
  };
}

function firstParagraph(text: string): string {
  const cut = text.indexOf('. ');
  const sentence = cut > 0 ? text.slice(0, cut + 1) : text;
  return sentence.length > 220 ? sentence.slice(0, 217).trimEnd() + '…' : sentence;
}

const memo = new Map<string, Page>();

function page(slug: string, source: string, release: string, language: string): Page {
  const memoKey = `${source}\u0000${release}\u0000${language}`;
  const known = memo.get(memoKey);
  if (known) return known;
  const made = build(slug, source, release, language);
  memo.set(memoKey, made);
  return made;
}

function build(slug: string, source: string, release: string, language: string): Page {
  const rendered = render(readRepo(source), { source, link: linkResolver(release, language) });
  // Summary: the first sentence after the title.
  const body = rendered.text.slice(rendered.title.length).trim();
  return { slug, title: rendered.title, source, summary: firstParagraph(body), rendered };
}

export function guides(release: string): Page[] {
  return listRepo('docs/guides')
    .filter((name) => name.endsWith('.md'))
    .map((name) => page(name.replace(/\.md$/, '').toLowerCase(), `docs/guides/${name}`, release, latestLanguage));
}

export function specs(language: string): Page[] {
  return SPEC_FILES.map((name) => page(name.toLowerCase(), `docs/spec/v0.1/${name}.md`, 'latest', language));
}

export function contentPage(name: string): Page {
  return page(name, `site/content/${name}.md`, 'latest', latestLanguage);
}

export function learnPages(): Page[] {
  if (!repoExists('site/content/learn')) return [];
  return listRepo('site/content/learn')
    .filter((name) => name.endsWith('.md') && name !== 'index.md')
    .map((name) => page(name.replace(/\.md$/, ''), `site/content/learn/${name}`, 'latest', latestLanguage));
}

export function learnIndex(): Page {
  return page('index', 'site/content/learn/index.md', 'latest', latestLanguage);
}
