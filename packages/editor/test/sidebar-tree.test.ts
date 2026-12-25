// @vitest-environment jsdom

import { describe, expect, test } from "vitest";
import type { PagesConfig } from "@posto/core/pagescms/config";
import type { FileGroup } from "@posto/ipc";
import { fileTreeData, sidebarFileLabel } from "../src/components/FileTree";
import { sidebarDisplayTree } from "../src/components/Sidebar";
import { owned } from "./owned";

const file = (path: string) => ({ name: path.split("/").pop()!, path });

describe("sidebarDisplayTree", () => {
  test("uses a custom entry label in the sidebar and otherwise shows the filename", () => {
    const entry = {
      name: "getting-started.mdx",
      path: "/repo/docs/getting-started.mdx",
      title: "Frontmatter title",
      frontmatter: { title: "Frontmatter title" },
    };
    const collection = {
      name: "docs",
      type: "collection" as const,
      path: "docs",
      fields: [],
    };

    expect(sidebarFileLabel(entry, collection)).toBe("getting-started.mdx");
    expect(sidebarFileLabel(entry, { ...collection, entryName: "Guide: {fields.title}" })).toBe(
      "Guide: Frontmatter title",
    );
    expect(sidebarFileLabel(entry, { ...collection, entryName: "{fields.missing}" })).toBe(
      "getting-started.mdx",
    );
  });

  test("names an entry that only has a place in a list by what its values call it", () => {
    const named = (positional: boolean) => ({
      name: "1",
      path: "/repo/_data/team.yml",
      title: "Ada",
      dataEntry: {
        collection: "team",
        id: "1",
        path: [0],
        format: "yaml" as const,
        identity: { positional, id: null, content: "0", shared: false, list: "0" },
      },
    });
    expect(sidebarFileLabel(named(true), null)).toBe("Ada");
    expect(sidebarFileLabel(named(false), null)).toBe("1");
  });

  test("lists a collection that is one file with the loose files, by its label", () => {
    const settings = {
      name: "settings",
      label: "Site settings",
      type: "file" as const,
      path: "_config.yml",
      fields: [],
    };
    const config: PagesConfig = { media: [], content: [settings] };
    const groups: FileGroup[] = [
      { label: "", path: "/repo", files: [file("/repo/about.md")] },
      {
        label: "Site settings",
        path: "/repo",
        files: [file("/repo/_config.yml")],
        collection: "settings",
      },
    ];
    const nodes = sidebarDisplayTree(groups, config, "/repo");
    expect(nodes.map((node) => node.group.label)).toEqual(["", ""]);
    expect(sidebarFileLabel(nodes[1].group.files[0], nodes[1].collection)).toBe("Site settings");
  });

  test("models the docs app as one open collection with closed nested folders", () => {
    const root = "/repo/apps/docs";
    const directory = `${root}/src/content/docs`;
    const groups: FileGroup[] = [
      {
        label: "src/content/docs",
        path: directory,
        files: [file(`${directory}/index.mdx`), file(`${directory}/install.mdx`)],
      },
      {
        label: "src/content/docs/development",
        path: `${directory}/development`,
        files: [file(`${directory}/development/getting-started.md`)],
      },
      {
        label: "src/content/docs/deployment/github",
        path: `${directory}/deployment/github`,
        files: [file(`${directory}/deployment/github/tracking-deployment-status.md`)],
      },
      {
        label: "src/content/docs/features",
        path: `${directory}/features`,
        files: [file(`${directory}/features/editing-a-site.md`)],
      },
      {
        label: "src/content/docs/frameworks/astro",
        path: `${directory}/frameworks/astro`,
        files: [file(`${directory}/frameworks/astro/getting-started.md`)],
      },
      {
        label: "src/content/docs/frameworks/pages-cms",
        path: `${directory}/frameworks/pages-cms`,
        files: [file(`${directory}/frameworks/pages-cms/getting-started.md`)],
      },
    ];
    const config: PagesConfig = {
      media: [],
      content: [
        {
          name: "docs",
          label: "Docs",
          type: "collection",
          path: "src/content/docs",
          fields: [],
        },
      ],
    };

    const [docs] = sidebarDisplayTree(owned(config, root, groups), config, root);

    expect(docs.group.label).toBe("Docs");
    expect(docs.exact).toBe(true);
    expect(docs.defaultOpen).toBe(true);
    expect(docs.group.files.map((entry) => entry.name)).toEqual(["index.mdx", "install.mdx"]);
    expect(docs.children.map((child) => child.group.label)).toEqual([
      "development",
      "deployment",
      "features",
      "frameworks",
    ]);
    expect(docs.children.every((child) => child.defaultOpen === false)).toBe(true);

    const deployment = docs.children[1];
    expect(deployment.group.files).toEqual([]);
    expect(deployment.children[0]).toMatchObject({
      depth: 2,
      defaultOpen: false,
      group: { label: "github" },
    });

    const frameworks = docs.children[3];
    expect(frameworks.group.files).toEqual([]);
    expect(frameworks.children.map((child) => child.group.label)).toEqual(["astro", "pages-cms"]);

    const [mantineDocs] = fileTreeData([docs]);
    expect(mantineDocs.label).toBe("Docs");
    expect(mantineDocs.children?.map((child) => child.label)).toEqual([
      "index.mdx",
      "install.mdx",
      "development",
      "deployment",
      "features",
      "frameworks",
    ]);
    expect(mantineDocs.children?.[3].children?.[0].label).toBe("github");
  });

  test("a collection's folder is where its files are, which can be below its base", () => {
    const config: PagesConfig = {
      media: [],
      content: ["blog", "docs"].map((name) => ({
        name,
        type: "collection" as const,
        path: "content",
        include: [`${name}/**/*.md`],
        fields: [],
      })),
    };
    const groups: FileGroup[] = ["blog", "docs"].map((name) => ({
      label: `content/${name}`,
      path: `/site/content/${name}`,
      collection: name,
      files: [file(`/site/content/${name}/a.md`)],
    }));
    const folders = Object.fromEntries(
      ["blog", "docs"].map((name) => [
        name,
        { folder: `content/${name}`, newEntries: `content/${name}` },
      ]),
    );

    const tree = sidebarDisplayTree(groups, config, "/site", folders);

    expect(tree.map((node) => [node.group.label, node.exact, node.children.length])).toEqual([
      ["blog", true, 0],
      ["docs", true, 0],
    ]);
  });

  test("infers ordinary parent folders and keeps each filesystem root open", () => {
    const groups: FileGroup[] = [
      {
        label: "public",
        path: "/site/public",
        files: [file("/site/public/robots.txt")],
      },
      {
        label: "src/pages",
        path: "/site/src/pages",
        files: [file("/site/src/pages/index.mdx")],
      },
      {
        label: "src/pages/blog",
        path: "/site/src/pages/blog",
        files: [file("/site/src/pages/blog/index.mdx")],
      },
      {
        label: "Styles",
        path: "/site",
        kind: "styles",
        files: [file("/site/src/styles/global.css")],
      },
    ];

    const tree = sidebarDisplayTree(groups, null, "/site");

    expect(tree.map((node) => node.group.label)).toEqual(["public", "src", "Styles"]);
    expect(tree.map((node) => node.defaultOpen)).toEqual([true, true, true]);
    expect(tree[1].children[0]).toMatchObject({
      depth: 1,
      defaultOpen: false,
      group: { label: "pages" },
    });
    expect(tree[1].children[0].children[0]).toMatchObject({
      depth: 2,
      defaultOpen: false,
      group: { label: "blog" },
    });
  });
});
