import type { Metadata } from 'next';
import { Prose } from '@/components/prose';
import { contentPage } from '@/lib/content';
import { readJson } from '@/lib/repo';

export const metadata: Metadata = { title: 'Install' };

type Platform = { target: string; name: string; archive: string; sha256: string; bytes: number };
type ReleaseFiles = { base: string; releases: { version: string; candidate: boolean; platforms: Platform[] }[] };

function megabytes(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

export default function Install() {
  const files = readJson<ReleaseFiles>('site/releases.json');
  const page = contentPage('install');
  const latest = files.releases[files.releases.length - 1];
  return (
    <div className="prose">
      <div dangerouslySetInnerHTML={{ __html: page.rendered.html }} />
      <h2 id="downloads">Downloads</h2>
      <p>
        Release <code>{latest.version}</code>{latest.candidate ? ' (release candidate)' : ''}. Each archive has a
        checksum file with the same name and the extension <code>.sha256</code>.
      </p>
      <table>
        <thead>
          <tr><th>Platform</th><th>Archive</th><th>Size</th><th>SHA-256</th></tr>
        </thead>
        <tbody>
          {latest.platforms.map((platform) => (
            <tr key={platform.target}>
              <td>{platform.name}</td>
              <td>
                <a href={`${files.base}${latest.version}/${platform.archive}`}>{platform.archive}</a>
                {' '}(<a href={`${files.base}${latest.version}/${platform.archive}.sha256`}>checksum</a>)
              </td>
              <td>{megabytes(platform.bytes)}</td>
              <td><code>{platform.sha256}</code></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
