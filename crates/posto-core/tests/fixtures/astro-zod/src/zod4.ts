import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import * as z from 'zod';

const category = z.object({
  name: z.string(),
  get children() {
    return z.array(category).optional();
  },
});

const special = defineCollection({
  loader: glob({ base: './src/data/special', pattern: '*.md' }),
  schema: z.strictObject({
    email: z.email(),
    url: z.url(),
    http: z.url({ protocol: /^https$/ }),
    uuid: z.uuid(),
    uuid4: z.uuidv4(),
    guid: z.guid(),
    ip: z.ipv4(),
    range: z.cidrv4(),
    phone: z.e164(),
    base64: z.base64(),
    day: z.iso.date(),
    moment: z.iso.datetime(),
    local: z.iso.datetime({ local: true }),
    zoned: z.iso.datetime({ offset: true }),
    minutes: z.iso.datetime({ precision: -1 }),
    clock: z.iso.time(),
    seconds: z.iso.time({ precision: 0 }),
    span: z.iso.duration(),
    int: z.int().min(1),
    int32: z.int32(),
    float: z.float32(),
    level: z.enum({ Low: 'low', High: 'high' }),
    several: z.literal(['a', 'b', 1]),
    caught: z.string().catch('x'),
    caughtOptional: z.number().optional().catch(3),
    prefault: z.string().prefault('p'),
    piped: z.string().pipe(z.string().min(2)),
    pipedDate: z.string().pipe(z.coerce.date()),
    pipedNumber: z.string().transform(Number).pipe(z.number()),
    required: z.string().optional().nonoptional(),
    preprocessed: z.preprocess((value) => value, z.string()),
    record: z.record(z.enum(['a', 'b']), z.string()),
    partialRecord: z.partialRecord(z.enum(['a', 'b']), z.string()),
    loose: z.looseObject({ a: z.string() }),
    safe: z.object({ a: z.string() }).safeExtend({ b: z.number() }),
    category,
    categories: z.array(category),
    meta: z.string().meta({ title: 'T', description: 'D' }),
    lower: z.string().lowercase(),
    flag: z.stringbool(),
    json: z.json().optional(),
    custom: z.custom<string>((value) => typeof value === 'string'),
    undefinedOr: z.string().or(z.undefined()),
    refined: z.object({ a: z.string() }).refine(() => true),
    xor: z.xor([z.string(), z.number()]),
    requiredDefault: z.object({ a: z.string().default('x'), b: z.string().optional() }).required(),
    readonly: z.array(z.string()).readonly(),
    unwrapped: z.string().optional().unwrap(),
    template: z.templateLiteral(['v', z.number()]),
  }),
});

export const own = { special };
