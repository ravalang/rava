import type { Metadata } from 'next';
import { Prose } from '@/components/prose';
import { contentPage } from '@/lib/content';

export const metadata: Metadata = { title: 'Privacy' };

export default function Privacy() {
  return <Prose html={contentPage('privacy').rendered.html} />;
}
