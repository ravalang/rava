import { Prose } from '@/components/prose';
import { contentPage } from '@/lib/content';

export default function Home() {
  return <Prose html={contentPage('home').rendered.html} />;
}
