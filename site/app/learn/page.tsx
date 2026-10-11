import type { Metadata } from 'next';
import { Prose } from '@/components/prose';
import { learnIndex } from '@/lib/content';

export const metadata: Metadata = { title: 'Learn' };

export default function Learn() {
  return <Prose html={learnIndex().rendered.html} />;
}
