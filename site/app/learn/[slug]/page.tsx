import type { Metadata } from 'next';
import { Prose } from '@/components/prose';
import { learnPages } from '@/lib/content';

export function generateStaticParams() {
  return learnPages().map((page) => ({ slug: page.slug }));
}

async function pageFor(params: Promise<{ slug: string }>) {
  const { slug } = await params;
  const page = learnPages().find((candidate) => candidate.slug === slug);
  if (!page) throw new Error(`unknown lesson ${slug}`);
  return page;
}

export async function generateMetadata({ params }: { params: Promise<{ slug: string }> }): Promise<Metadata> {
  return { title: (await pageFor(params)).title };
}

export default async function Lesson({ params }: { params: Promise<{ slug: string }> }) {
  const page = await pageFor(params);
  return (
    <Prose html={page.rendered.html} headings={page.rendered.headings} />
  );
}
