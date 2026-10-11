// The search index the Rust server reads (Design 134, decision 6): one entry per page, and one
// per library function so that a search for a function name lands on its heading.
import { contentPage, guideAddress, guides, learnIndex, learnPages, specAddress, specs } from '@/lib/content';
import { functionId, moduleSlug, modules } from '@/lib/library';
import { buildRelease, languages } from '@/lib/versions';

export const dynamic = 'force-static';

type Entry = { url: string; title: string; section: string; headings: string[]; text: string };

export function GET() {
  const entries: Entry[] = [];
  const add = (url: string, title: string, section: string, headings: string[], text: string) =>
    entries.push({ url, title, section, headings, text });
  for (const name of ['home', 'install', 'privacy']) {
    const page = contentPage(name);
    add(name === 'home' ? '/' : `/${name}/`, page.title, 'Site', page.rendered.headings.map((h) => h.text), page.rendered.text);
  }
  const index = learnIndex();
  add('/learn/', index.title, 'Learn', index.rendered.headings.map((h) => h.text), index.rendered.text);
  for (const lesson of learnPages()) add(`/learn/${lesson.slug}/`, lesson.title, 'Learn', lesson.rendered.headings.map((h) => h.text), lesson.rendered.text);
  for (const guide of guides(buildRelease)) {
    add(guideAddress(buildRelease, guide.slug), guide.title, 'Docs', guide.rendered.headings.map((h) => h.text), guide.rendered.text);
  }
  for (const language of languages) {
    for (const spec of specs(language)) add(specAddress(language, spec.slug), spec.title, 'Spec', spec.rendered.headings.map((h) => h.text), spec.rendered.text);
  }
  for (const module of modules) {
    const base = `/docs/${buildRelease}/library/${moduleSlug(module.domain)}/`;
    add(base, module.domain, 'Library', [], module.functions.map((fn) => `${fn.name} ${fn.summary}`).join(' '));
    for (const fn of module.functions) {
      add(`${base}#${functionId(fn)}`, `${module.domain}: ${fn.name}`, 'Library', [], [fn.header, fn.summary, ...fn.sections.map((section) => section.text)].join(' '));
    }
  }
  return Response.json({ release: buildRelease, entries });
}
