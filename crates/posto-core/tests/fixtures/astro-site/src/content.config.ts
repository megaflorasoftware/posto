// A synthetic content config in the shapes real sites use. The generated
// schemas in .astro/collections match it.
import { defineCollection, reference, type SchemaContext } from 'astro:content';
import { z } from 'astro/zod';
import { file, glob } from 'astro/loaders';
import { feedLoader } from './lib/feed';

export const gallerySchema = ({ image }: SchemaContext) =>
  z.object({
    image: image(),
    alt: z.string(),
    credit: z.string().optional(),
  });

export const photoSchema = ({ image }: SchemaContext) =>
  z.object({
    image: image().describe('value=posto.media.photo-cdn'),
    alt: z.string().optional(),
    taken_at: z.date().optional().describe('initial=schema.image.capture-date'),
    tags: z.array(z.string()).default([]),
    width: z.number().optional().describe('value=schema.image.width'),
    height: z.number().optional().describe('value=schema.image.height'),
    srcset: z.string().optional().describe('value=schema.image.srcset'),
    placeholder: z
      .string()
      .optional()
      .describe("value=schema.image.placeholder"),
    focus: z.number().optional().describe(`initial=schema.picture.width`),
  });

const gallery = defineCollection({
  loader: glob({
    pattern: [
      '**/*.{yml,yaml}',
      '!clips/**/*.{yml,yaml}',
      '!photos/**/*.{yml,yaml}',
    ],
    base: './src/media',
  }),
  schema: gallerySchema,
});

const photos = defineCollection({
  loader: glob({ pattern: '**/*.{yml,yaml}', base: './src/media/photos' }),
  schema: photoSchema,
});

const clips = defineCollection({
  loader: glob({
    pattern: '**/*.{yml,yaml}',
    base: './src/media/clips',
  }),
  schema: z.object({
    video: z.string().regex(/^\.\/.+\.(mp4|webm)$/),
    title: z.string(),
  }),
});

const posts = defineCollection({
  loader: glob({ pattern: ['*.md', '*.mdx'], base: './src/posts' }),
  schema: ({ image }) =>
    z.object({
      title: z.string().min(1).max(120),
      slug: z.string().regex(/^[a-z0-9-]+$/),
      description: z.string().optional(),
      publish_date: z.date(),
      updated: z.string().date().nullable(),
      icon: z.enum(['sun', 'moon', 'star']),
      kind: z.literal('article'),
      draft: z.boolean().default(false),
      rating: z.number().int().min(1).lt(6).optional(),
      weight: z.number().nullable(),
      mixed: z.union([z.string(), z.number()]).default(1),
      author: reference("people"),
      tags: z.array(reference(`topics`)).min(1).max(5),
      hero: image().optional(),
      seo: z.object({
        image: image().optional(),
        noindex: z.boolean(),
        keywords: z.array(z.string()).default([]),
      }),
      links: z.array(z.object({ label: z.string(), url: z.string().url().optional() })).optional(),
      matrix: z.array(z.array(z.number())).optional(),
      extra: z.any(),
    }),
});

const pages = defineCollection({
  loader: glob({ pattern: '*.mdx', base: 'src/pages' }),
  schema: z.object({
    layout: z.enum(['../layouts/Page.astro', '../layouts/Wide.astro']),
    title: z.string(),
    description: z.string().optional(),
    published: z.coerce.date().optional(),
  }),
});

const people = defineCollection({
  loader: file('./src/data/people.json'),
  schema: z.object({ id: z.string(), name: z.string(), avatar: z.string().optional() }),
});

const topics = defineCollection({
  loader: glob({ pattern: "**/*.md", base: "./src/topics", generateId: ({ data }) => data.title }),
  schema: z.object({ title: z.string() }),
});

const feed = defineCollection({
  loader: feedLoader({ url: 'https://example.com/feed.xml' }),
  schema: z.object({ title: z.string(), url: z.string().optional() }),
});

const docs = defineCollection({
  loader: glob({ pattern: '**/*.mdoc', base: './src/docs' }),
  schema: z.object({ title: z.string() }),
});

export const collections = {
  posts,
  pages,
  'gallery': gallery,
  photos,
  clips,
  people,
  topics,
  feed,
  docs,
};
