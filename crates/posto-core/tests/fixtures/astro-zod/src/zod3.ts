import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import { z } from 'astro/zod';

const special = defineCollection({
  loader: glob({ base: './src/data/special', pattern: '*.md' }),
  schema: z.object({
    caught: z.string().catch('x'),
    caughtOptional: z.number().optional().catch(undefined),
    piped: z.string().pipe(z.string().min(2)),
    pipedDate: z.string().pipe(z.coerce.date()),
    pipedNumber: z.string().transform(Number).pipe(z.number()),
    record: z.record(z.number()),
    cuid: z.string().cuid(),
    ip: z.string().ip(),
    base64: z.string().base64(),
    safe: z.number().safe(),
    big: z.bigint().optional(),
    map: z.map(z.string(), z.string()).optional(),
    deep: z.object({ a: z.string() }).nonstrict(),
    augmented: z.object({ a: z.string() }).augment({ b: z.number() }),
    unwrapped: z.string().optional().unwrap(),
    element: z.array(z.string()).element,
    requiredDefault: z.object({ a: z.string().default('x'), b: z.string().optional() }).required(),
  }),
});

export const own = { special };
