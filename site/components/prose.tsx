import type { Heading } from '@/lib/markdown';
import { escapeHtml } from '@/lib/highlight';

/** A "On this page" list of the level-2 headings, as HTML, or an empty string for a short page. */
export function tocHtml(headings: Heading[]): string {
  const items = headings.filter((heading) => heading.level === 2);
  if (items.length < 3) return '';
  const list = items.map((item) => `<li><a href="#${item.id}">${escapeHtml(item.text)}</a></li>`).join('');
  return `<nav class="toc" aria-label="On this page"><p>On this page</p><ul>${list}</ul></nav>`;
}

/** Rendered Markdown. With headings, the contents list follows the page title. */
export function Prose({ html, headings }: { html: string; headings?: Heading[] }) {
  const content = headings ? html.replace('</h1>', `</h1>${tocHtml(headings)}`) : html;
  return <div className="prose" dangerouslySetInnerHTML={{ __html: content }} />;
}

export function Toc({ headings }: { headings: Heading[] }) {
  const html = tocHtml(headings);
  return html ? <div dangerouslySetInnerHTML={{ __html: html }} /> : null;
}
