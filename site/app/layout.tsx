import './generated.css';
import type { Metadata } from 'next';
import Link from 'next/link';
import { latestLanguage, latestRelease } from '@/lib/versions';
import { Badge } from '@/components/ui/badge';

export const metadata: Metadata = {
  title: { default: 'Rava', template: '%s · Rava' },
  description: 'Rava is a general-purpose, statically typed language that compiles ahead of time to native executables.',
};

const nav = [
  { href: `/docs/${latestRelease.version}/`, label: 'Docs' },
  { href: `/spec/${latestLanguage}/`, label: 'Spec' },
  { href: '/learn/', label: 'Learn' },
  { href: '/install/', label: 'Install' },
  { href: '/search/', label: 'Search' },
];

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body className="min-h-screen antialiased">
        {process.env.RAVA_SITE_PREVIEW === '1' ? (
          <div className="border-b border-border bg-muted px-4 py-1.5 text-center text-sm text-muted-foreground">
            Development preview of unreleased changes. Release candidate <code>{latestRelease.version}</code> remains the download.
          </div>
        ) : latestRelease.candidate ? (
          <div className="border-b border-border bg-muted px-4 py-1.5 text-center text-sm text-muted-foreground">
            Release candidate <code>{latestRelease.version}</code>: not a full release.
          </div>
        ) : null}
        <header className="border-b border-border">
          <div className="mx-auto flex max-w-5xl flex-wrap items-center justify-between gap-3 px-4 py-3">
            <Link href="/" className="text-lg font-semibold">Rava</Link>
            <nav aria-label="Main" className="flex flex-wrap gap-5 text-sm">
              {nav.map((item) => (
                <Link key={item.href} href={item.href} className="underline-offset-4 hover:underline">{item.label}</Link>
              ))}
            </nav>
          </div>
        </header>
        <main className="mx-auto max-w-5xl px-4 py-10">{children}</main>
        <footer className="border-t border-border">
          <div className="mx-auto flex max-w-5xl flex-wrap items-center justify-between gap-3 px-4 py-6 text-sm text-muted-foreground">
            <span>© ravalang. Licensed under MIT or Apache-2.0.</span>
            <span className="flex flex-wrap items-center gap-4">
              <Badge>{latestRelease.version}</Badge>
              <Link href="/privacy/" className="underline underline-offset-4">Privacy</Link>
              <a href="/consent/" className="underline underline-offset-4">Cookie choices</a>
            </span>
          </div>
        </footer>
      </body>
    </html>
  );
}
