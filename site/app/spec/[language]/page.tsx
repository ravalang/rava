import type { Metadata } from 'next';
import Link from 'next/link';
import { Card, CardDescription, CardTitle } from '@/components/ui/card';
import { specAddress, specs } from '@/lib/content';
import { languages } from '@/lib/versions';

export const metadata: Metadata = { title: 'Specification' };

export function generateStaticParams() {
  return languages.map((language) => ({ language }));
}

export default async function Spec({ params }: { params: Promise<{ language: string }> }) {
  const { language } = await params;
  return (
    <div>
      <div className="prose">
        <h1>Specification, language {language}</h1>
        <p>
          The specification defines Rava {language}. Language 0.0.1 is the same language without the 0.0.2 additions;
          the specification says which rules each version has.
        </p>
      </div>
      <div className="mt-6 grid gap-4 sm:grid-cols-3">
        {specs(language).map((page) => (
          <Card key={page.slug}>
            <CardTitle><Link href={specAddress(language, page.slug)} className="underline underline-offset-4">{page.title}</Link></CardTitle>
            <CardDescription>{page.summary}</CardDescription>
          </Card>
        ))}
      </div>
    </div>
  );
}
