import type { Metadata } from 'next';
import Link from 'next/link';
import { Prose, Toc } from '@/components/prose';
import { functionId, moduleBySlug, moduleHtml, moduleSlug, modules } from '@/lib/library';
import { buildRelease } from '@/lib/versions';

export function generateStaticParams() {
  return modules.map((module) => ({ release: buildRelease, module: moduleSlug(module.domain) }));
}

export async function generateMetadata({ params }: { params: Promise<{ release: string; module: string }> }): Promise<Metadata> {
  const { module } = await params;
  return { title: moduleBySlug(module).domain };
}

export default async function ModulePage({ params }: { params: Promise<{ release: string; module: string }> }) {
  const { release, module: slug } = await params;
  const module = moduleBySlug(slug);
  const body = moduleHtml(module);
  return (
    <>
      <div className="prose">
        <p className="text-sm"><Link href={`/docs/${release}/library/`} className="underline underline-offset-4">Library reference</Link></p>
        <h1><code>{module.domain}</code></h1>
        <p>
          {module.functions.length} functions and {module.types.length} types. Import it with
          <code> import {module.domain} as Name</code>.
          {module.language === '0.0.2' ? ' It needs language 0.0.2.' : ''}
        </p>
        <p className="text-sm text-muted-foreground">
          Functions: {module.functions.map((fn, index) => (
            <span key={fn.name}>{index > 0 ? ', ' : ''}<a href={`#${functionId(fn)}`}>{fn.name}</a></span>
          ))}
        </p>
      </div>
      <Toc headings={body.headings} />
      <Prose html={body.html} />
    </>
  );
}
