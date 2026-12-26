// Passed on from here, as larger sites do.
export { z } from 'astro/zod';
import { z } from 'astro/zod';
import { reference } from 'astro:content';

export enum Level {
  Low = 'low',
  High = 'high',
}
export enum Rank {
  First = 1,
  Second,
  Third,
}
export const SIZES = ['s', 'm', 'l'] as const;
export const CATEGORIES = {
  news: { title: 'News' },
  notes: { title: 'Notes' },
} as const;
export const OPTIONS = [
  { value: 'red', label: 'Red' },
  { value: 'blue', label: 'Blue' },
];
export const LIMITS = { title: 60, summary: 160 };
export const SLUG = /^[a-z0-9-]+$/;
export const seo = z.object({
  title: z.string().max(LIMITS.title).optional(),
  description: z.string().max(LIMITS.summary).optional(),
  noindex: z.boolean().default(false),
});
export const dates = { published: z.coerce.date(), updated: z.coerce.date().optional() };
export const base = ({ image }: { image: any }) =>
  z.object({
    title: z.string().min(1).max(LIMITS.title),
    cover: z.object({ src: image(), alt: z.string().default('') }).optional(),
    ...dates,
  });
export function linkTo(collection: any, required = false) {
  const link = reference(collection);
  return required ? link : link.optional();
}
