// @ts-check
import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";

// https://astro.build/config
export default defineConfig({
  integrations: [
    starlight({
      title: "Posto",
      components: {
        Sidebar: "./src/components/Sidebar.astro",
      },
      logo: {
        src: "../../src-tauri/icons/icon.png",
        alt: "Posto app logo",
      },
      social: [
        {
          icon: "github",
          label: "GitHub",
          href: "https://github.com/megaflorasoftware/posto",
        },
      ],
      sidebar: [
        {
          label: "Editors",
          items: [
            {
              label: "Getting started",
              items: [
                { label: "What is Posto?", slug: "what-is-posto" },
                { label: "Install Posto", slug: "install" },
                {
                  label: "Opening your first site",
                  slug: "getting-started",
                },
              ],
            },
            {
              label: "Using Posto",
              items: [
                {
                  label: "Editing a site",
                  slug: "features/editing-a-site",
                },
                {
                  label: "Previewing a site",
                  slug: "features/previewing-a-site",
                },
                {
                  label: "Publishing a site",
                  slug: "features/publishing-a-site",
                },
                {
                  label: "Managing site media",
                  slug: "features/managing-site-media",
                },
                {
                  label: "Environment setup",
                  slug: "features/environment-setup",
                },
              ],
            },
            {
              label: "Deployments",
              items: [
                {
                  label: "Tracking GitHub deployments",
                  slug: "deployment/github/tracking-deployment-status",
                },
              ],
            },
          ],
        },
        {
          label: "Developers",
          items: [
            {
              label: "Astro sites",
              items: [
                {
                  label: "Getting started",
                  slug: "frameworks/astro/getting-started",
                },
                {
                  label: "Typed collections",
                  slug: "frameworks/astro/typed-collections",
                },
                {
                  label: "Media libraries",
                  slug: "frameworks/astro/media-libraries",
                },
                {
                  label: "Components and MDX",
                  slug: "frameworks/astro/components-and-mdx",
                },
              ],
            },
            { label: "Eleventy sites", slug: "frameworks/eleventy" },
            { label: "Hugo sites", slug: "frameworks/hugo" },
            { label: "Jekyll sites", slug: "frameworks/jekyll" },
            { label: "Zola sites", slug: "frameworks/zola" },
            { label: "Next.js, Nuxt, and other apps", slug: "frameworks/app-frameworks" },
            {
              label: "Content libraries",
              items: [
                { label: "Nuxt Content", slug: "frameworks/nuxt-content" },
                {
                  label: "Content Collections, Velite, and Fumadocs",
                  slug: "frameworks/content-libraries",
                },
              ],
            },
            {
              label: "Describing collections",
              slug: "frameworks/describing-collections",
            },
            {
              label: "Describing a whole site",
              slug: "frameworks/describing-a-site",
            },
            { label: "CDN media", slug: "frameworks/cdn-media" },
            {
              label: "Contributing to Posto",
              items: [{ autogenerate: { directory: "development" } }],
            },
          ],
        },
      ],
    }),
  ],
});
