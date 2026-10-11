import type { Metadata } from 'next';
import Link from 'next/link';
import { Button } from '@/components/ui/button';

export const metadata: Metadata = { title: 'Cookie choices' };

// The server handles the form (POST /consent/); the page needs no JavaScript.
export default function Consent() {
  return (
    <div className="prose">
      <h1>Cookie choices</h1>
      <p>
        This site records how it is used; <Link href="/privacy/">the privacy page</Link> lists what. You can also let
        it recognise you when you come back, with two cookies: <code>rava_visitor</code>, which lasts 400 days, and
        <code> rava_session</code>, which ends when you close the browser. Your choice is remembered in a third
        cookie, <code>rava_consent</code>.
      </p>
      <form method="post" action="/consent/" className="flex gap-3">
        <input type="hidden" name="return" value="/privacy/" />
        <Button type="submit" name="choice" value="accept" variant="outline">Accept</Button>
        <Button type="submit" name="choice" value="reject" variant="outline">Reject</Button>
      </form>
    </div>
  );
}
