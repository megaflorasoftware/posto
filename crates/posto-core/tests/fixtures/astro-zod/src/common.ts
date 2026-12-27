import { defineCollection, reference } from 'astro:content';
import { file, glob } from 'astro/loaders';
import { base, CATEGORIES, dates, Level, OPTIONS, Rank, seo, SIZES, SLUG, z } from './lib/shared';
import * as shared from './lib/shared';

const md = (name: string) => glob({ base: `./src/data/${name}`, pattern: '**/*.md' });

const text = defineCollection({
  loader: md('text'),
  schema: z.object({
    plain: z.string(),
    short: z.string().min(2).max(10),
    exact: z.string().length(4),
    filled: z.string().nonempty(),
    twice: z.string().min(2).min(5).max(9).max(7),
    email: z.string().email(),
    url: z.string().url(),
    uuid: z.string().uuid(),
    slug: z.string().regex(SLUG, 'Lowercase only'),
    loose: z.string().regex(/^a.c$/is),
    several: z.string().regex(/^a/).regex(/b$/),
    starts: z.string().startsWith('https://x.y'),
    ends: z.string().endsWith('.png'),
    holds: z.string().includes('a+b'),
    neat: z.string().trim().toLowerCase(),
    day: z.string().date(),
    moment: z.string().datetime(),
    zoned: z.string().datetime({ offset: true, precision: 3 }),
    clock: z.string().time(),
    span: z.string().duration(),
    ids: z.object({ a: z.string().cuid2(), b: z.string().nanoid(), c: z.string().ulid(), d: z.string().emoji() }),
    described: z.string().describe('What it is'),
    describedLast: z.string().describe('One').min(2).describe('Two'),
    mailOr: z.string().email().or(z.literal('')),
  }),
});

const numbers = defineCollection({
  loader: md('numbers'),
  schema: z.object({
    plain: z.number(),
    range: z.number().min(1).max(5),
    whole: z.number().int().min(0),
    above: z.number().gt(1).lt(10),
    positive: z.number().positive(),
    negative: z.number().negative(),
    nonnegative: z.number().nonnegative(),
    nonpositive: z.number().nonpositive(),
    both: z.number().min(1).positive(),
    steps: z.number().multipleOf(5),
    finite: z.number().finite(),
    coerced: z.coerce.number().int(),
    halves: z.number().min(-0.5).max(1.5).default(0.25),
  }),
});

const choices = defineCollection({
  loader: md('choices'),
  schema: z.object({
    listed: z.enum(['a', 'b']),
    shared: z.enum(SIZES),
    keys: z.enum(Object.keys(CATEGORIES) as [string, ...string[]]),
    mapped: z.enum(OPTIONS.map((option) => option.value) as [string, ...string[]]),
    spread: z.enum([...SIZES, 'xl']),
    level: z.nativeEnum(Level),
    rank: z.nativeEnum(Rank),
    record: z.nativeEnum({ Up: 'up', Down: 'down' } as const),
    only: z.literal('x'),
    yes: z.literal(true),
    one: z.literal(1),
    literals: z.union([z.literal('a'), z.literal(2), z.literal(false)]),
    enums: z.union([z.enum(['a', 'b']), z.enum(['b', 'c'])]),
    fewer: z.enum(['a', 'b', 'c']).exclude(['b']),
    some: z.enum(['a', 'b', 'c']).extract(['a', 'c']),
    names: z.object({ first: z.string(), last: z.string() }).keyof(),
    initial: z.enum(SIZES).default('m'),
    fromEnum: z.nativeEnum(Level).default(Level.High),
  }),
});

const optional = defineCollection({
  loader: md('optional'),
  schema: z.object({
    optional: z.string().optional(),
    nullable: z.string().nullable(),
    nullish: z.number().nullish(),
    optionalNullable: z.string().optional().nullable(),
    nullableOptional: z.string().nullable().optional(),
    optionalNullableObject: z.object({ a: z.string() }).optional().nullable(),
    optionalNullableDate: z.date().optional().nullable(),
    optionalNullableList: z.array(z.string()).optional().nullable(),
    optionalNullableEnum: z.enum(['a', 'b']).optional().nullable(),
    around: z.optional(z.string()),
    aroundNull: z.nullable(z.number()),
    initial: z.string().default('x'),
    made: z.array(z.string()).default(() => []),
    optionalInitial: z.string().optional().default('y'),
    initialNullable: z.boolean().default(true).nullable(),
    now: z.date().default(() => new Date()),
    moment: z.coerce.date().default(new Date('2020-01-01')),
    object: z.object({ a: z.number().default(1) }).default({ a: 2 }),
    items: z.array(z.string().optional()),
    readonly: z.string().readonly(),
    branded: z.string().brand('Id'),
  }),
});

const effects = defineCollection({
  loader: md('effects'),
  schema: z
    .object({
      transformed: z.string().transform((value) => value.length),
      optionalTransformed: z.string().optional().transform((value) => value ?? 'none'),
      refined: z.string().refine((value) => value !== 'x', { message: 'No' }),
      strict: z.number().superRefine(() => {}),
      dated: z.string().or(z.date()).transform((value) => new Date(value)),
      listed: z.array(z.string()).transform((tags) => tags.map((tag) => tag.toLowerCase())),
      preprocessed: z.preprocess((value) => value ?? undefined, z.string().optional()),
      merged: z.string().default('a').transform((value) => value.trim()),
      required: z.boolean().refine((value) => value),
      chain: z.array(z.string()).default([]).transform((all) => [...new Set(all)]),
      split: z.string().transform((value) => value.split(',')).optional(),
    })
    .refine((data) => Boolean(data)),
});

const lists = defineCollection({
  loader: md('lists'),
  schema: z.object({
    plain: z.array(z.string()),
    few: z.array(z.string()).min(1).max(3),
    exact: z.array(z.number()).length(2),
    filled: z.array(z.string()).nonempty(),
    after: z.string().min(1).array(),
    afterMax: z.string().array().max(4).optional(),
    objects: z.array(z.object({ name: z.string(), url: z.string().url().optional() })),
    nested: z.array(z.array(z.string())),
    refs: z.array(reference('text')).default([]),
    enums: z.array(z.enum(SIZES)).optional(),
    dates: z.array(z.date()),
    pair: z.tuple([z.string(), z.number()]),
    rest: z.tuple([z.string()]).rest(z.number()),
    mixed: z.array(z.union([z.string(), z.object({ a: z.string() })])),
    scalars: z.array(z.union([z.number(), z.boolean()])),
    maybe: z.array(z.string().nullable()),
  }),
});

const unions = defineCollection({
  loader: md('unions'),
  schema: z.object({
    textOrNumber: z.union([z.string(), z.number()]),
    numberOrFlag: z.union([z.number(), z.boolean()]),
    flagOrWord: z.boolean().or(z.literal('auto')),
    numberOrWord: z.union([z.number(), z.literal('auto')]),
    limitedNumberOrWord: z.union([z.number().int().min(1), z.enum(['auto', 'full'])]),
    mailOrNumber: z.union([z.string().email(), z.number()]),
    shortOrNumber: z.union([z.string().max(3), z.number()]),
    three: z.union([z.string(), z.number(), z.boolean()]),
    maybeThree: z.union([z.string(), z.number(), z.boolean()]).nullable().optional(),
    dateOrText: z.union([z.date(), z.string()]),
    dateOrNumber: z.union([z.date(), z.number()]),
    textOrObject: z.union([z.string(), z.object({ src: z.string(), alt: z.string() })]),
    textOrList: z.union([z.string(), z.array(z.string())]),
    objects: z.union([z.object({ a: z.string() }), z.object({ a: z.string(), b: z.number() })]),
    kinds: z.discriminatedUnion('kind', [
      z.object({ kind: z.literal('image'), src: z.string() }),
      z.object({ kind: z.literal('quote'), text: z.string(), by: z.string().optional() }),
    ]),
    blocks: z.array(
      z.discriminatedUnion('type', [
        z.object({ type: z.literal('a'), size: z.enum(SIZES) }),
        z.object({ type: z.enum(['b', 'c']), size: z.number() }),
      ]),
    ),
    both: z.intersection(z.object({ a: z.string() }), z.object({ b: z.string().optional() })),
    mapped: z.union(SIZES.map((size) => z.literal(size)) as any),
  }),
});

const derived = z.object({ title: z.string(), draft: z.boolean().optional(), order: z.number(), note: z.string().default('') });
const objects = defineCollection({
  loader: md('objects'),
  schema: ({ image, ...rest }) =>
    base({ image, ...rest }).extend({
      seo,
      maybeSeo: seo.optional(),
      title: z.string().optional(),
      ...derived.pick({ order: true }).shape,
      merged: seo.merge(z.object({ canonical: z.string().url() })),
      picked: derived.pick({ draft: true, title: true }),
      omitted: derived.omit({ note: true }),
      partial: derived.partial(),
      partialSome: derived.partial({ title: true }),
      required: derived.required(),
      requiredSome: derived.required({ draft: true }),
      strict: derived.strict(),
      passthrough: derived.passthrough(),
      strip: derived.strip(),
      catchall: z.object({ a: z.string() }).catchall(z.number()),
      empty: z.object({}),
      extended: derived.extend({ order: z.string(), last: z.number() }),
      spread: z.object({ first: z.string(), ...derived.shape, order: z.boolean() }),
      member: derived.shape.title,
      record: z.record(z.string(), z.number()),
      recordOfObjects: z.record(z.string(), z.object({ a: z.string() })),
      photos: z.array(z.object({ image: image(), caption: z.string().optional() })),
      by: shared.linkTo('text', true),
      either: image().or(z.string().url()),
    }),
});

const comment: any = z.object({ text: z.string(), replies: z.array(z.lazy(() => comment)).optional() });
const odd = defineCollection({
  loader: md('odd'),
  schema: z.object({
    any: z.any(),
    unknown: z.unknown(),
    optionalAny: z.any().optional(),
    flag: z.coerce.boolean(),
    text: z.coerce.string(),
    comment,
    comments: z.array(comment),
    'dashed-name': z.string(),
    1: z.string(),
    nothing: z.null(),
    late: z.lazy(() => z.string().optional()),
    set: z.set(z.string()).optional(),
    body: z.string(),
  }),
});

const entries = defineCollection({
  loader: file('src/data/entries.json'),
  schema: z.object({ id: z.string(), name: z.string(), born: z.coerce.date().nullish(), ...dates }),
});

const page = defineCollection({
  loader: md('page'),
  schema: z.union([
    z.object({ layout: z.literal('a'), title: z.string() }),
    z.object({ layout: z.literal('b'), title: z.string(), size: z.number() }),
  ]),
});

export const common = { text, numbers, choices, optional, effects, lists, unions, objects, odd, entries, page };
