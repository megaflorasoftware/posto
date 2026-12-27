---
title: Components and MDX
description: Discover and insert Astro components, edit recognized props, and reorder component blocks in MDX.
---

In `.mdx` files, Posto can insert site components and render recognized props as form fields. The underlying file remains standard Astro [MDX](https://docs.astro.build/en/guides/integrations-guide/mdx/) using the site's own [components](https://docs.astro.build/en/basics/astro-components/).

## How it works

- **Discovery.** Posto looks in `src/components` (or `components` in your `srcDir`) and then `components` for `.astro`, `.tsx`, `.jsx`, `.vue`, and `.svelte` files. An `index` file is named after its folder: `Tabs/index.astro` is `Tabs`.
- **Insertion.** Choosing a component from the palette inserts its tag into the body and adds the matching `import` statement: a default import, or a named one for a `.tsx` or `.jsx` file without a default export. A component whose name is already taken in the document gets a number, as in `Card2`. An import is removed once nothing in the document uses any of its names.
- **Props.** Posto reads declared props and renders recognized types with the same controls used for collection fields.
- **Reordering.** Drag a component card to move it in the body. Components in slots can be reordered within the slot, and compatible blocks can be moved into nested slots.

## Supported prop types

Props map to controls the same way collection fields do:

- **Strings** → text input. A string-literal union such as `"sm" | "md" | "lg"` becomes a select dropdown.
- **Numbers** → number input.
- **Booleans** → toggle switch.
- **Objects** → nested field group.
- **References** to a collection → entry dropdown.

A toggle shows the default the component gives the prop, as in `const { open = true } = Astro.props`, and turning it off writes `open={false}`.

For an Astro component these come from its `Props` interface:

```astro
---
// src/components/Callout.astro
interface Props {
  title: string;
  variant?: "note" | "tip" | "warning";  // → select dropdown
  dismissible?: boolean;                  // → toggle
}
const { title, variant = "note", dismissible = false } = Astro.props;
---
```

### Types from other files

The `Props` type can use aliases, interfaces, `extends`, intersections and utility types such as `Omit` and `Partial`, and types imported from other files. Posto follows relative imports, with or without an extension, index files, and the `paths` in `tsconfig.json` or `jsconfig.json`. It doesn't look into packages.

## Not supported

Some prop types do not have a dedicated form control:

- **Functions, dates, tuples** and other values that aren't plain data are edited as raw expressions. An expression is written to the file once it's complete.
- **Types that can't be found**, such as those from packages, are edited as text. If the prop already holds an expression, it stays one.
- **`HTMLAttributes`** and other types from packages that `Props` extends: their props appear once they're used on the component.

Posto parses the component's TypeScript but doesn't type-check it. A declaration it can't work out falls back to a text or expression input without preventing the component from being edited. Hover over the icon beside the component's name to see why: a check mark means every prop was recognized.
