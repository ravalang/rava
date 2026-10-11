import type { Metadata } from 'next';
import { Prose } from '@/components/prose';
import { specs } from '@/lib/content';
import { languages } from '@/lib/versions';

export function generateStaticParams() {
  return languages.flatMap((language) => specs(language).map((page) => ({ language, slug: page.slug })));
}

async function pageFor(params: Promise<{ language: string; slug: string }>) {
  const { language, slug } = await params;
  const page = specs(language).find((candidate) => candidate.slug === slug);
  if (!page) throw new Error(`unknown specification page ${slug}`);
  return page;
}

export async function generateMetadata({ params }: { params: Promise<{ language: string; slug: string }> }): Promise<Metadata> {
  return { title: (await pageFor(params)).title };
}

export default async function SpecPage({ params }: { params: Promise<{ language: string; slug: string }> }) {
  const page = await pageFor(params);
  return (
    <Prose html={page.rendered.html} headings={page.rendered.headings} />
  );
}
