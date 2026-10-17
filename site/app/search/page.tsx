import type { Metadata } from 'next';
import { Button } from '@/components/ui/button';

export const metadata: Metadata = { title: 'Search' };

// The server answers /search/?q=… with results. This page is the form, which works without JavaScript,
// and the element the server puts the results in. React leaves the contents of an element set with
// dangerouslySetInnerHTML alone when it hydrates the page, so the results stay; anywhere else in the
// page they would not match React's tree, and React would replace them.
export default function Search() {
  return (
    <div className="prose">
      <h1>Search</h1>
      <form action="/search/" method="get" role="search" className="flex max-w-xl gap-2">
        <label htmlFor="q" className="sr-only">Search the site</label>
        <input id="q" name="q" type="search" required className="h-9 flex-1 rounded-md border border-border bg-background px-3" />
        <Button type="submit">Search</Button>
      </form>
      <div id="search-results" suppressHydrationWarning dangerouslySetInnerHTML={{ __html: '' }} />
    </div>
  );
}
