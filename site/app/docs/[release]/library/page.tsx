import type { Metadata } from 'next';
import Link from 'next/link';
import { Badge } from '@/components/ui/badge';
import { moduleSlug, modules } from '@/lib/library';
import { buildRelease } from '@/lib/versions';

export const metadata: Metadata = { title: 'Library reference' };

export function generateStaticParams() {
  return [{ release: buildRelease }];
}

export default async function Library({ params }: { params: Promise<{ release: string }> }) {
  const { release } = await params;
  return (
    <div>
      <div className="prose">
        <h1>Library reference</h1>
        <p>
          The {modules.length} modules {process.env.RAVA_SITE_PREVIEW === '1' ? 'in this development build based on' : 'bundled with release'} {release}. Import a module explicitly and list it under
          <code> [standard] modules</code> in the manifest. Modules marked <em>language 0.0.2</em> need a package that
          selects language 0.0.2.
        </p>
      </div>
      <table className="prose mt-6 w-full text-sm">
        <thead>
          <tr><th>Module</th><th>Functions</th><th>Types</th><th>Needs</th></tr>
        </thead>
        <tbody>
          {modules.map((module) => (
            <tr key={module.domain}>
              <td><Link href={`/docs/${release}/library/${moduleSlug(module.domain)}/`} className="underline underline-offset-4"><code>{module.domain}</code></Link></td>
              <td>{module.functions.length}</td>
              <td>{module.types.length}</td>
              <td>{module.language === '0.0.2' ? <Badge>language 0.0.2</Badge> : 'language 0.0.1 or 0.0.2'}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
