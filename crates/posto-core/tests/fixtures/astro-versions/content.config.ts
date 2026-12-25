import { defineCollection, reference } from 'astro:content';
import { file, glob } from 'astro/loaders';
import { z } from 'astro/zod';

const teams = defineCollection({
  loader: glob({ base: './src/teams', pattern: '**/*.md' }),
  schema: z.object({ name: z.string() }),
});

const people = defineCollection({
  loader: file('src/data/people.json'),
  schema: z.object({
    name: z.string(),
    team: reference('teams').optional(),
    links: z.array(z.object({ url: z.string().url() })).optional(),
  }),
});

const seo = z.object({ title: z.string(), noindex: z.boolean().default(false) });
const tag = z.enum(['a', 'b']);
const nav: any = z.object({ label: z.string(), children: z.lazy(() => z.array(nav)).optional() });

const things = defineCollection({
  loader: glob({ base: './src/things', pattern: '*.md' }),
  schema: ({ image }) =>
    z.object({
      title: z.string(),
      flagged: z.string().regex(/^[a-z]+$/i).optional(),
      cover: image().optional(),
      day: z.date().optional(),
      stamp: z.date().default(() => new Date()),
      textDay: z.string().date().optional(),
      textTime: z.string().datetime().optional(),
      offsetTime: z.string().datetime({ offset: true }).optional(),
      localTime: z.string().datetime({ local: true }).optional(),
      positive: z.number().positive().optional(),
      below: z.number().lt(6).optional(),
      whole: z.number().int().optional(),
      site: z.string().url().optional(),
      mail: z.string().email().optional(),
      maybeText: z.string().nullable(),
      maybeCount: z.number().nullable(),
      maybeDay: z.date().nullable(),
      maybeTag: tag.nullable(),
      nullish: z.string().nullish(),
      size: z.union([z.literal('s'), z.literal('m')]).optional(),
      columns: z.union([z.literal(1), z.literal(2)]).optional(),
      width: z.union([z.boolean(), z.literal('full')]).optional(),
      mixed: z.union([z.string(), z.number()]).optional(),
      draft: z.boolean().default(true),
      status: z.enum(['new', 'old']).default('old'),
      tags: z.array(z.string()).default(['x']),
      seo,
      og: seo.optional(),
      first: tag.optional(),
      picks: z.array(tag).optional(),
      author: reference('people').optional(),
      meta: z.object({ author: reference('teams') }).optional(),
      both: z.object({ a: z.string() }).and(z.object({ b: z.number() })).optional(),
      link: z
        .discriminatedUnion('type', [
          z.object({ type: z.literal('url'), href: z.string().url(), label: z.string() }),
          z.object({ type: z.literal('entry'), to: reference('people'), label: z.string() }),
        ])
        .optional(),
      blocks: z
        .array(
          z.discriminatedUnion('kind', [
            z.object({ kind: z.literal('text'), value: z.string() }),
            z.object({ kind: z.literal('count'), value: z.number() }),
          ]),
        )
        .optional(),
      person: z
        .union([z.object({ name: z.string() }), z.object({ name: z.string(), age: z.number() })])
        .optional(),
      nav: nav.optional(),
      scores: z.record(z.string(), z.number()).optional(),
      point: z.tuple([z.number(), z.number()]).optional(),
      matrix: z.array(z.array(z.number())).optional(),
      toggle: z.union([z.boolean(), z.object({ min: z.number() })]).optional(),
      extra: z.any().optional(),
    }),
});

const pages = defineCollection({
  loader: glob({ base: './src/entries', pattern: '*.md' }),
  schema: z.discriminatedUnion('layout', [
    z.object({ layout: z.literal('article'), title: z.string() }),
    z.object({ layout: z.literal('link'), title: z.string(), url: z.string().url() }),
  ]),
});

const joined = defineCollection({
  loader: glob({ base: './src/joined', pattern: '*.md' }),
  schema: z.object({ title: z.string() }).and(z.object({ order: z.number() })),
});

const plain = defineCollection({ loader: glob({ base: './src/plain', pattern: '*.md' }) });

export const collections = { teams, people, things, pages, joined, plain };
