// The generated library reference (scripts/reference.mjs): modules, their types and functions.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { SITE } from './repo';
import { escapeHtml, highlightRava } from './highlight';
import { renderInline } from './markdown';
import { exampleRelease } from './examples';
import { slugify } from './utils';

type Section = { key: string; title: string; state: string; text: string };
type LibraryExample = { id: string; mode: string; code: string };
export type LibraryFunction = {
  name: string; header: string; summary: string; capabilities: string[]; profiles: string[];
  sections: Section[]; examples: LibraryExample[];
};
export type LibraryType = { name: string; kind: string; declaration: string; summary: string };
export type LibraryModule = {
  domain: string; path: string; language: string; profiles: string[]; types: LibraryType[]; functions: LibraryFunction[];
};
type Library = { release: string; modules: LibraryModule[] };

const library: Library = JSON.parse(readFileSync(path.join(SITE, 'generated/library.json'), 'utf8'));
if (library.release !== exampleRelease) {
  throw new Error(`the library reference is for ${library.release} but the examples ran on ${exampleRelease}`);
}

export const libraryRelease = library.release;
export const modules = library.modules;

export function moduleSlug(domain: string): string {
  return domain.replace(/^Rava\./, '').toLowerCase();
}

export function moduleBySlug(slug: string): LibraryModule {
  const found = modules.find((module) => moduleSlug(module.domain) === slug);
  if (!found) throw new Error(`unknown module ${slug}`);
  return found;
}

export function functionId(fn: LibraryFunction): string {
  return slugify(fn.name);
}

function figure(code: string, mode: string): string {
  return `<figure class="example"><div class="example-caption"><span>Compiled on ${process.env.RAVA_SITE_PREVIEW === '1' ? 'development build based on' : 'release'} ${escapeHtml(libraryRelease)}</span>${mode === 'test' ? '<span>documentation test</span>' : ''}</div><pre><code class="language-rava">${highlightRava(code.replace(/\n$/, ''))}</code></pre></figure>`;
}

/** The module page body. */
export function moduleHtml(module: LibraryModule): { html: string; headings: { level: number; id: string; text: string }[]; text: string } {
  const headings: { level: number; id: string; text: string }[] = [];
  let html = '';
  const plain: string[] = [];
  if (module.types.length > 0) {
    headings.push({ level: 2, id: 'types', text: 'Types' });
    html += '<h2 id="types">Types</h2>';
    for (const type of module.types) {
      const id = `type-${slugify(type.name)}`;
      headings.push({ level: 3, id, text: type.name });
      html += `<h3 id="${id}">${escapeHtml(type.name)}</h3>`;
      html += `<pre><code class="language-rava-declaration">${highlightRava(type.declaration)}</code></pre>`;
      if (type.summary) html += `<p>${renderInline(type.summary)}</p>`;
      plain.push(type.name, type.summary);
    }
  }
  headings.push({ level: 2, id: 'functions', text: 'Functions' });
  html += '<h2 id="functions">Functions</h2>';
  for (const fn of module.functions) {
    const id = functionId(fn);
    headings.push({ level: 3, id, text: fn.name });
    html += `<section class="fn-doc"><h3 id="${id}">${escapeHtml(fn.name)}</h3>`;
    html += `<pre><code class="language-rava-declaration">${highlightRava(fn.header.replace(/\s=$/, ''))}</code></pre>`;
    if (fn.summary) html += `<p>${renderInline(fn.summary)}</p>`;
    plain.push(fn.name, fn.summary);
    if (fn.sections.length > 0) {
      html += '<dl class="sections">';
      for (const section of fn.sections) {
        const inapplicable = section.state === 'inapplicable';
        html += `<dt>${escapeHtml(section.title)}${inapplicable ? ' (not applicable)' : ''}</dt><dd>${renderInline(section.text.replace(/\n+/g, ' '))}</dd>`;
        plain.push(section.text);
      }
      html += '</dl>';
    }
    for (const example of fn.examples) html += figure(example.code, example.mode);
    html += '</section>';
  }
  return { html, headings, text: plain.join(' ') };
}
