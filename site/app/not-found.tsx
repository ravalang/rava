import Link from 'next/link';

export default function NotFound() {
  return (
    <div className="prose">
      <h1>Page not found</h1>
      <p>This address has no page. Try the <Link href="/search/">search</Link> or the <Link href="/">home page</Link>.</p>
    </div>
  );
}
