// @vitest-environment jsdom

import { beforeEach, describe, expect, test, vi } from "vitest";
import type { MediaLibrary, PagesConfig } from "@posto/core/pagescms/config";
import type { FileGroup } from "@posto/ipc";

const { files, invoke, readStats } = vi.hoisted(() => {
  const files = new Map<string, string>();
  const readStats = { active: 0, maxActive: 0, delay: false };
  const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
    if (command === "read_text_file") {
      readStats.active += 1;
      readStats.maxActive = Math.max(readStats.maxActive, readStats.active);
      try {
        if (readStats.delay) {
          await new Promise((resolve) => setTimeout(resolve, 0));
        }
        return files.get(args?.path as string) ?? "";
      } finally {
        readStats.active -= 1;
      }
    }
    if (command === "write_text_file") {
      files.set(args?.path as string, args?.content as string);
      return null;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  return { files, invoke, readStats };
});

vi.mock("@posto/ipc", () => ({ invoke }));

import {
  applyImageLibraryReferenceUpdates,
  planImageLibraryReferenceUpdates,
  planMarkdownMediaReferenceUpdates,
  rewriteMarkdownImageDestinations,
  rewriteMarkdownMediaDestinations,
} from "../src/imageLibraryReferences";
import { DEFAULT_LAYOUT } from "@posto/core/media/layout";
import { owned } from "./owned";

describe("image library reference updates", () => {
  beforeEach(() => {
    files.clear();
    invoke.mockClear();
    readStats.active = 0;
    readStats.maxActive = 0;
    readStats.delay = false;
  });

  test("updates alt text on Markdown images that use a CDN URL", async () => {
    const root = "/site";
    const path = `${root}/src/content/posts/hello.md`;
    const url = "https://media.example.com/images/harbor-1a2b3c4d.jpg";
    files.set(path, `---\ntitle: Hello\n---\n![Old alt](${url})\n`);
    const library: MediaLibrary = {
      collection: "images",
      base: "src/data/images",
      patterns: ["**/*.yaml"],
      metadataExtensions: ["yaml"],
      imageFieldPath: ["src"],
      fields: [],
    };
    const config: PagesConfig = {
      media: [{ name: "default", input: "public", output: "/" }],
      mediaLibraries: [library],
      content: [{ name: "posts", type: "collection", path: "src/content/posts", fields: [] }],
    };

    const plan = await planImageLibraryReferenceUpdates({
      root,
      config,
      groups: owned(config, root, [
        { path: "src/content/posts", files: [{ name: "hello.md", path }] },
      ] as FileGroup[]),
      library,
      relocations: [
        {
          oldEntryId: "harbor",
          newEntryId: "harbor",
          oldImagePath: url,
          newImagePath: url,
          newAlt: "New alt",
        },
      ],
    });

    expect(plan.writes[0]?.content).toContain(`![New alt](${url})`);
  });

  test("rewrites configured frontmatter fields, collection references, and Markdown images", async () => {
    const root = "/site";
    const path = `${root}/src/content/posts/hello.md`;
    files.set(
      path,
      `---\nhero: /images/old/photo.jpg\nrelated: old/photo\n---\n![Photo](/images/old/photo.jpg)\n`,
    );
    const library: MediaLibrary = {
      collection: "images",
      base: "public/images",
      patterns: ["**/*.{yml,yaml,json}"],
      metadataExtensions: ["yml"],
      imageFieldPath: ["image"],
      fields: [],
    };
    const config: PagesConfig = {
      media: [{ name: "images", input: "public/images", output: "/images" }],
      mediaLibraries: [library],
      content: [
        {
          name: "posts",
          type: "collection",
          path: "src/content/posts",
          fields: [
            { name: "hero", type: "image" },
            {
              name: "related",
              type: "reference",
              options: { collection: "images", idScheme: "framework" },
            },
            { name: "body", type: "rich-text" },
          ],
        },
      ],
    };
    const groups: FileGroup[] = [
      { label: "posts", path: `${root}/src/content/posts`, files: [{ name: "hello.md", path }] },
    ];
    const plan = await planImageLibraryReferenceUpdates({
      root,
      config,
      groups: owned(config, root, groups),
      library,
      relocations: [
        {
          oldEntryId: "old/photo",
          newEntryId: "archive/photo",
          oldImagePath: `${root}/public/images/old/photo.jpg`,
          newImagePath: `${root}/public/images/archive/photo.jpg`,
        },
      ],
    });

    expect(plan.replacements).toBe(3);
    expect(plan.writes).toHaveLength(1);
    await applyImageLibraryReferenceUpdates(plan);
    expect(files.get(path)).toContain('hero: "/images/archive/photo.jpg"');
    expect(files.get(path)).toContain('related: "archive/photo"');
    expect(files.get(path)).toContain("![Photo](/images/archive/photo.jpg)");
  });

  test("rewrites document-relative library images when an asset outside public moves", async () => {
    const root = "/site";
    const path = `${root}/src/content/posts/hello.mdx`;
    files.set(path, "![Photo](../photos/old/photo.jpg)\n");
    const library: MediaLibrary = {
      collection: "photos",
      base: "src/content/photos",
      patterns: ["**/*.yml"],
      metadataExtensions: ["yml"],
      imageFieldPath: ["image"],
      fields: [],
    };
    const config: PagesConfig = {
      media: [],
      mediaLibraries: [library],
      content: [
        {
          name: "posts",
          type: "collection",
          path: "src/content/posts",
          fields: [{ name: "body", type: "rich-text" }],
        },
      ],
    };

    const plan = await planImageLibraryReferenceUpdates({
      root,
      config,
      groups: owned(config, root, [
        {
          label: "posts",
          path: `${root}/src/content/posts`,
          files: [{ name: "hello.mdx", path }],
        },
      ]),
      library,
      relocations: [
        {
          oldEntryId: "old/photo",
          newEntryId: "archive/photo",
          oldImagePath: `${root}/src/content/photos/old/photo.jpg`,
          newImagePath: `${root}/src/content/photos/archive/photo.jpg`,
        },
      ],
    });

    expect(plan.replacements).toBe(1);
    await applyImageLibraryReferenceUpdates(plan);
    expect(files.get(path)).toBe("![Photo](../photos/archive/photo.jpg)\n");
  });

  test("does not rewrite Markdown examples in fenced code", () => {
    const result = rewriteMarkdownImageDestinations(
      "![live](/old.jpg)\n```md\n![example](/old.jpg)\n```\n",
      new Map([["/old.jpg", "/new.jpg"]]),
    );
    expect(result.replacements).toBe(1);
    expect(result.content).toBe("![live](/new.jpg)\n```md\n![example](/old.jpg)\n```\n");
  });

  test("plans public-media path rewrites for md and mdx files only", async () => {
    const mdPath = "/site/posts/one.md";
    const mdxPath = "/site/posts/two.mdx";
    const markdownPath = "/site/posts/three.markdown";
    files.set(
      mdPath,
      "![One](/images/old%20photo.jpg?size=2)\n[Download](/images/old%20photo.jpg)\n",
    );
    files.set(
      mdxPath,
      '<audio controls src="images/old%20photo.jpg"></audio>\n```md\n[Example](images/old%20photo.jpg)\n```\n',
    );
    files.set(markdownPath, "![Three](/images/old%20photo.jpg)\n");
    const groups: FileGroup[] = [
      {
        label: "posts",
        path: "/site/posts",
        files: [
          { name: "one.md", path: mdPath },
          { name: "two.mdx", path: mdxPath },
          { name: "three.markdown", path: markdownPath },
        ],
      },
    ];
    const plan = await planMarkdownMediaReferenceUpdates({
      layout: DEFAULT_LAYOUT,
      groups,
      replacements: new Map([
        ["/images/old%20photo.jpg", "/images/new%20photo.jpg"],
        ["images/old%20photo.jpg", "images/new%20photo.jpg"],
      ]),
    });

    expect(plan.replacements).toBe(3);
    expect(plan.writes.map((write) => write.path)).toEqual([mdPath, mdxPath]);
    await applyImageLibraryReferenceUpdates(plan);
    expect(files.get(mdPath)).toBe(
      "![One](/images/new%20photo.jpg?size=2)\n[Download](/images/new%20photo.jpg)\n",
    );
    expect(files.get(mdxPath)).toBe(
      '<audio controls src="images/new%20photo.jpg"></audio>\n```md\n[Example](images/old%20photo.jpg)\n```\n',
    );
    expect(files.get(markdownPath)).toBe("![Three](/images/old%20photo.jpg)\n");
  });

  test("bounds concurrent content reads while planning reference updates", async () => {
    const paths = Array.from({ length: 40 }, (_unused, index) => `/site/posts/${index}.md`);
    for (const path of paths) files.set(path, "No media references\n");
    readStats.delay = true;

    await planMarkdownMediaReferenceUpdates({
      layout: DEFAULT_LAYOUT,
      groups: [
        {
          label: "posts",
          path: "/site/posts",
          files: paths.map((path) => ({ name: path.split("/").at(-1) ?? path, path })),
        },
      ],
      replacements: new Map(),
    });

    expect(readStats.maxActive).toBeGreaterThan(1);
    expect(readStats.maxActive).toBeLessThanOrEqual(8);
  });

  test("rewrites links and source attributes without touching fenced examples", () => {
    const result = rewriteMarkdownMediaDestinations(
      '[file](/old.pdf)\n<video src="/old.pdf"></video>\n```md\n[file](/old.pdf)\n```\n',
      new Map([["/old.pdf", "/new.pdf"]]),
    );

    expect(result.replacements).toBe(2);
    expect(result.content).toBe(
      '[file](/new.pdf)\n<video src="/new.pdf"></video>\n```md\n[file](/old.pdf)\n```\n',
    );
  });

  test("plans document-relative rewrites for moved media outside public", async () => {
    const first = "/site/src/content/posts/one.md";
    const nested = "/site/src/content/posts/nested/two.mdx";
    files.set(first, "![One](../../assets/old.jpg)\n");
    files.set(nested, '<img src="../../../assets/old.jpg" />\n');
    const groups: FileGroup[] = [
      {
        label: "posts",
        path: "/site/src/content/posts",
        files: [
          { name: "one.md", path: first },
          { name: "two.mdx", path: nested },
        ],
      },
    ];

    const plan = await planMarkdownMediaReferenceUpdates({
      layout: DEFAULT_LAYOUT,
      root: "/site",
      groups,
      replacements: new Map(),
      relocations: [
        {
          from: "/site/src/assets/old.jpg",
          to: "/site/src/assets/archive/new.jpg",
        },
      ],
    });

    expect(plan.replacements).toBe(2);
    await applyImageLibraryReferenceUpdates(plan);
    expect(files.get(first)).toBe("![One](../../assets/archive/new.jpg)\n");
    expect(files.get(nested)).toBe('<img src="../../../assets/archive/new.jpg" />\n');
  });

  test("syncs metadata alt text to direct Markdown images in md and mdx files only", async () => {
    const root = "/site";
    const mdPath = `${root}/src/content/posts/hello.md`;
    const mdxPath = `${root}/src/content/posts/hello.mdx`;
    const markdownPath = `${root}/src/content/posts/hello.markdown`;
    files.set(
      mdPath,
      "![Old alt](/images/old/photo.jpg)\n```md\n![Example](/images/old/photo.jpg)\n```\n",
    );
    files.set(
      mdxPath,
      '![Old alt](/images/old/photo.jpg)\n<Image src="/images/old/photo.jpg" alt="Old alt" />\n',
    );
    files.set(markdownPath, "![Old alt](/images/old/photo.jpg)\n");
    const library: MediaLibrary = {
      collection: "images",
      base: "public/images",
      patterns: ["**/*.yml"],
      metadataExtensions: ["yml"],
      imageFieldPath: ["image"],
      fields: [],
    };
    const config: PagesConfig = {
      media: [{ name: "images", input: "public/images", output: "/images" }],
      mediaLibraries: [library],
      content: [
        {
          name: "posts",
          type: "collection",
          path: "src/content/posts",
          fields: [{ name: "body", type: "rich-text" }],
        },
      ],
    };
    const groups: FileGroup[] = [
      {
        label: "posts",
        path: `${root}/src/content/posts`,
        files: [
          { name: "hello.md", path: mdPath },
          { name: "hello.mdx", path: mdxPath },
          { name: "hello.markdown", path: markdownPath },
        ],
      },
    ];

    const plan = await planImageLibraryReferenceUpdates({
      root,
      config,
      groups: owned(config, root, groups),
      library,
      relocations: [
        {
          oldEntryId: "old/photo",
          newEntryId: "old/photo",
          oldImagePath: `${root}/public/images/old/photo.jpg`,
          newImagePath: `${root}/public/images/old/photo.jpg`,
          newAlt: "New [alt]",
        },
      ],
    });

    expect(plan.replacements).toBe(2);
    await applyImageLibraryReferenceUpdates(plan);
    expect(files.get(mdPath)).toBe(
      "![New \\[alt\\]](/images/old/photo.jpg)\n```md\n![Example](/images/old/photo.jpg)\n```\n",
    );
    expect(files.get(mdxPath)).toBe(
      '![New \\[alt\\]](/images/old/photo.jpg)\n<Image src="/images/old/photo.jpg" alt="Old alt" />\n',
    );
    expect(files.get(markdownPath)).toBe("![Old alt](/images/old/photo.jpg)\n");

    const repeatedPlan = await planImageLibraryReferenceUpdates({
      root,
      config,
      groups: owned(config, root, groups),
      library,
      relocations: [
        {
          oldEntryId: "old/photo",
          newEntryId: "old/photo",
          oldImagePath: `${root}/public/images/old/photo.jpg`,
          newImagePath: `${root}/public/images/old/photo.jpg`,
          newAlt: "New [alt]",
        },
      ],
    });
    expect(repeatedPlan).toEqual({ writes: [], replacements: 0 });
  });

  test("rewrites image paths and collection IDs in data-document entries", async () => {
    const root = "/site";
    const path = `${root}/src/data/posts.yml`;
    files.set(path, "- id: first\n  hero: /images/old/photo.jpg\n  related: old/photo\n");
    const library: MediaLibrary = {
      collection: "images",
      base: "public/images",
      patterns: ["**/*.yml"],
      metadataExtensions: ["yml"],
      imageFieldPath: ["image"],
      fields: [],
    };
    const config: PagesConfig = {
      media: [{ name: "images", input: "public/images", output: "/images" }],
      mediaLibraries: [library],
      content: [
        {
          name: "posts",
          type: "collection",
          path: "src/data/posts.yml",
          dataFile: { path: "src/data/posts.yml", format: "yaml" },
          fields: [
            { name: "hero", type: "image" },
            { name: "related", type: "reference", options: { collection: "images" } },
          ],
        },
      ],
    };
    const groups: FileGroup[] = [{ label: "posts", path, files: [{ name: "first", path }] }];
    const plan = await planImageLibraryReferenceUpdates({
      root,
      config,
      groups: owned(config, root, groups),
      library,
      relocations: [
        {
          oldEntryId: "old/photo",
          newEntryId: "archive/photo",
          oldImagePath: `${root}/public/images/old/photo.jpg`,
          newImagePath: `${root}/public/images/archive/photo.jpg`,
        },
      ],
    });

    expect(plan.replacements).toBe(2);
    await applyImageLibraryReferenceUpdates(plan);
    expect(files.get(path)).toContain('hero: "/images/archive/photo.jpg"');
    expect(files.get(path)).toContain('related: "archive/photo"');
  });
});
