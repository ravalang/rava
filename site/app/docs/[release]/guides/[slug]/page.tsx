import type { Metadata } from 'next';
import { Prose } from '@/components/prose';
import { guides } from '@/lib/content';
import { buildRelease } from '@/lib/versions';

export function generateStaticParams() {
  return guides(buildRelease).map((guide) => ({ release: buildRelease, slug: guide.slug }));
}

async function pageFor(params: Promise<{ release: string; slug: string }>) {
  const { release, slug } = await params;
  const page = guides(release).find((candidate) => candidate.slug === slug);
  if (!page) throw new Error(`unknown guide ${slug}`);
  return page;
}

export async function generateMetadata({ params }: { params: Promise<{ release: string; slug: string }> }): Promise<Metadata> {
  return { title: (await pageFor(params)).title };
}

export default async function Guide({ params }: { params: Promise<{ release: string; slug: string }> }) {
  const page = await pageFor(params);
  return (
    <Prose html={page.rendered.html} headings={page.rendered.headings} />
  );
}
