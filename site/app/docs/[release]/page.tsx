import type { Metadata } from 'next';
import Link from 'next/link';
import { Card, CardDescription, CardTitle } from '@/components/ui/card';
import { guideAddress, guides } from '@/lib/content';
import { modules } from '@/lib/library';
import { buildRelease } from '@/lib/versions';

export const metadata: Metadata = { title: 'Documentation' };

export function generateStaticParams() {
  return [{ release: buildRelease }];
}

export default async function Docs({ params }: { params: Promise<{ release: string }> }) {
  const { release } = await params;
  return (
    <div>
      <div className="prose">
        <h1>{process.env.RAVA_SITE_PREVIEW === '1' ? 'Development documentation' : `Documentation for ${release}`}</h1>
        <p>
          The guides show working programs and commands. The library reference documents every function of the
          bundled modules.
        </p>
      </div>
      <h2 className="mb-3 mt-8 text-xl font-semibold">Library reference</h2>
      <Card className="max-w-xl">
        <CardTitle><Link href={`/docs/${release}/library/`} className="underline underline-offset-4">All {modules.length} bundled modules</Link></CardTitle>
        <CardDescription>
          {modules.reduce((sum, module) => sum + module.functions.length, 0)} functions, each with its signature, contract and checked examples.
        </CardDescription>
      </Card>
      <h2 className="mb-3 mt-8 text-xl font-semibold">Guides</h2>
      <div className="grid gap-4 sm:grid-cols-2">
        {guides(release).map((guide) => (
          <Card key={guide.slug}>
            <CardTitle><Link href={guideAddress(release, guide.slug)} className="underline underline-offset-4">{guide.title}</Link></CardTitle>
            <CardDescription>{guide.summary}</CardDescription>
          </Card>
        ))}
      </div>
    </div>
  );
}
