# Site schemas and framework adapters

How Posto learns what a site contains, and what a framework has to provide.
This is the target design for the `astro-cleanup` branch. Where the code
differs, the code is what's left to change.

## Principles

- **Posto owns its schema format.** A site's schema comes from its framework
  and from `.posto/`. There is no `.pages.yml` support.
- **Rust is the specification.** Schemas, detection and adapters live in
  `posto-core`. Desktop is the primary client. iOS and Android ask Rust for the
  resolved project (`posto_engine::mobile`) and derive nothing in TypeScript.
- **Say "unknown" instead of guessing.** When a folder, reference target or
  value shape can't be determined, the model records that, a diagnostic explains
  it, and nothing is written on the strength of a guess.
- **Never damage a file.** Posto refuses an edit it can't write back faithfully,
  and syntax it doesn't understand is kept byte for byte.
- **Framework knowledge lives in adapters.** Outside `posto_core::project` (and
  a framework's own module, such as `posto_core::astro`), no code names a
  framework or assumes `public/`, `src/content` or Node.

## Where a schema comes from

1. The adapter's **derived config**: Astro's content collections. Frameworks
   without schemas derive collections from their folder conventions.
2. **`.posto/`**, merged on top by collection name. It adjusts derived
   collections and defines collections the framework doesn't describe.
3. **Inference** from the open file's own values, for files in no collection.

## The model

`SiteConfig` (formerly `PagesConfig`) holds `Collection`s (formerly
`ContentEntry`). Mobile reads their JSON, so a renamed key has to change in
`packages/core/src/pagescms/config.ts` too.

**Membership.** A collection is a base folder plus rules, not only a folder:

- `path`: the base folder, relative to the site.
- `include` / `exclude`: globs relative to `path`. Without `include`, every
  content file belongs. Matching a file, listing the sidebar, media references
  and publishing all use one membership function.
- `layout`: `file` (one file per entry), `bundle` (`<entry>/index.md` with its
  images beside it) or `mixed` (either, as in Hugo). An entry that is a folder
  is one row in the sidebar, and is renamed and deleted as one
  (`matching::bundle_folder`, `posto_engine::entry_files`). `dataFile` remains for many entries in one file.
- When two collections could hold a file, the more specific one wins: a single
  file, then explicit globs over a whole folder, then the longer base. A glob is
  explicit when it names a folder or a file (`blog/**/*.md`, `**/_index.md`).
  `**/*.md` only names a type, so it counts as the whole folder.
- A collection can be one file (`EntryType::File`): a home page, or a data file
  that is a single entry, such as a site's settings.

`posto_core::schema::matching` decides all of this. A reference may name any
file its collection holds, also one that a more specific collection edits.

**Unresolved.** A collection whose location isn't known has no `path`. It
matches no files, isn't given a guessed folder, and carries a diagnostic with
the code `UNRESOLVED_COLLECTION`. A place in `.posto/` settles it.

**Fields.** Known options are typed (`FieldOptions`), and unknown keys are kept.
A value whose shape the form can't edit has type `unsupported`: it's shown
read-only, never as an empty text box, and is kept as it is in the file.

**References** are resolved by field path, not field name.

**What the form writes.** Only what the user changed. A field's `default` goes
into new entries and new list items, never into a file that's already there.
Required means the key is there with a value of the right kind: `""` and `[]`
count unless the schema has a minimum. New entries and objects start with such
values (`schema::values`), and leave out what only the user can give.

A form's document can always be saved. A value the schema rejects never gets
into it: the form holds it beside the document (`posto_engine::form::held`),
shows it in place as not saved, and writes it once it's valid. The same goes for
list items without a value yet. Problems a file already had are shown, and block
nothing.

**Entries of data files.** A place in a file isn't an entry: a pull, another
editor or a delete can put another one there. Whoever holds on to an entry has a
`DataEntryRef`, with its ID or, in a list without IDs, a fingerprint of its
content. `project::entry_identity` finds it in the file as it is right before
every write, wherever it moved to, and says so when it's gone or could be more
than one. Then nothing is written. The open entry is followed from one version of
the file to the next by `CurrentFile`, which also knows what its own saves did.
Changes on both sides are merged by entry (`project::entry_merge`), as lines of
one entry can read like those of the next. "Keep my version" keeps the values the
user edited. An entry that was removed stays removed, and the user is told.
Phones ask Rust the same (`mobile::entries`): JavaScript hands back the
`DataEntryRef` and the text that has it there, and never looks an entry up itself. What rewrites whole files, such as publishing
and moving media, checks that the file is still the one it read.

An edit changes what it names and nothing else, so a YAML alias of a value that
changes gets its old value written out.

**Unions.** The fields of one branch carry `options.when`, a sibling field and
the values that pick the branch. Two branches may have a field of the same name,
so look fields up with the record they're in (`field_applies`).

**Defaults.** `default` is Posto's own, for new entries. One the framework's
build applies is `options.buildDefault`: the form shows it and never writes it.

**Inherited values.** `Collection.inherited` lists what entries get from
elsewhere in the site: the folder or file that gets them, the file they're from,
the values, and which of those a file's own are added to. `null` is a value that
only running the site would tell. `schema::inherited::for_file` puts them in the
fields of one file, as `options.inherited`. They're never written, not into new
entries either.

**Guessed collections** (`guessed`) follow from a site's folders, for want of a
config that names them. They have fields marked `inferred`, which are never
required and never limit a value. A place in `.posto/` replaces whatever was
guessed for it, and what it says of an inferred field goes over all of the
guess.

`schema::usage` makes those fields. `FieldUsage` counts what a sample of at most
300 entries has under each key, and a key becomes a field if a template for new
entries has it, the framework knows it, or more than one in ten entries use it.
`fields_in` then fits the fields to one file: a value of another kind gets a
field of its own kind, or an `unsupported` one, and so does a key that only this
file has.

**Suggestions.** `options.suggestions` are values other entries have, such as
tags. Any other is valid too, unlike in a `select`.

**Languages.** `SiteConfig.languages` has the site's languages, each with its
folder if it has one. Translations stay together in the sidebar and on renames.

## `.posto/`

JSON, tolerant of mistakes, unknown keys preserved on write.

`.posto/index.json`:

```json
{
  "version": 0,
  "project": "hugo",
  "collections": { "order": ["posts", "authors"] },
  "frontmatter": "toml",
  "dev": { "command": "hugo server --port {port}" },
  "media": {
    "folders": [{ "name": "photos", "input": "static/photos", "output": "/photos" }],
    "sources": []
  }
}
```

`.posto/collections/<name>.json`. Every key is optional. `path` makes the file
define a collection when the framework has none of that name, as do `dataFile`
(many entries in one JSON, YAML or TOML file) and `file` (one file that is all
there is). On a derived collection they replace the location:

```json
{
  "displayName": "Posts",
  "path": "content/posts",
  "include": ["**/*.md"],
  "exclude": ["**/_index.md"],
  "layout": "bundle",
  "fields": {
    "title": { "type": "string", "label": "Title", "required": true },
    "status": { "type": "select", "options": { "values": ["draft", "live"] } },
    "seo": { "type": "object", "fields": { "title": { "type": "string" } } },
    "slug": { "template": "{fields.title|slug}", "editBehavior": "manual" }
  }
}
```

`fields` is the map that already holds templates and rows, extended. On a
derived field it changes presentation (label, description, hidden, rows,
template, select labels, an image's media folder) and can't loosen or change the framework's type, except
to give a type to an `unsupported` one. A field the framework doesn't have is
added only when it has a `type`. In a collection `.posto/` defines, `fields` is
the whole schema; without any, fields are inferred. Existing files keep working
unchanged.

`frontmatter` decides for new files, whatever format the ones beside them have:
someone who sets it means it, and a site that mixes formats while it moves to one
needs it. Without it, a new file follows its collection.

Mistakes become diagnostics that name the file and key. The JSON Schemas in
`crates/posto-core/schemas` are both what editors complete from and what
`posto::check` walks, so a new key goes there first. A test checks that the
parser reads every key they offer.

## What an adapter provides

Beyond detection, derived config, invalidation, components and entry IDs, which
exist today:

- **Layout** (`SiteLayout`): the static folders and the public URL of each
  (Astro `public/`, Hugo `static/`, what Eleventy copies, Jekyll's whole site),
  source media folders, the base path that references need, and whether a page
  has the files beside its `index`. `reference` turns a file into what a
  document writes for it, and `files_at` turns an address into the files it can
  be. No layout has a folder the build writes. Those are listed apart: they're
  skipped when listing and watching, and not published unless the site commits
  them.
- **Dev server:** the command, the tools it needs and the path the site's pages
  are under. Only a site whose tools include Node is asked to install Node.
- **Frontmatter:** the formats the framework reads and its default for new
  files. Posto parses YAML (`---`), TOML (`+++`) and JSON, remembers which one a
  file used, and writes the same one back.
- **Body syntax:** which template syntax to keep verbatim (`{{ }}`, `{% %}`,
  Hugo shortcodes) and which component syntax can be edited as blocks (JSX in
  MDX, shortcodes). It depends on the project as well as the file extension.
- **Components:** the ones a site has, with their fields. Astro's come from
  component files, Hugo's from shortcode templates, and Eleventy's from the
  functions its config adds. Posto reads these and never runs them.
- **Routes:** which page each file makes, by the framework's conventions
  (`file_routes`), and the command with which the framework lists its pages
  itself, where it has one (`page_list`). `RouteIndex` joins the two and looks
  up pages by file and files by page. A route that isn't certain is only used
  once the dev server has served it.
- **Address:** what the config says the site's public address is, and the static
  folders, which can have a `CNAME`.

- **New entries:** a collection's filename template says where they go, which
  can be a folder (`{primary}/index.md`), and `starting_content` what's in them.
  `entry_name` can keep a part of a name that means something.
- **Packages:** folders with themes and the like (`package_folders`). What's in
  a repository of its own, or ignored by the site's, isn't listed.

`ProjectIo::front_matter` is how adapters read entries. The desktop remembers
what it read until the file changes, so deriving fields, listing files and
finding routes parse each file once.

Detection markers and skipped folders have one definition, in `posto-core`,
which the backend uses too.

## Astro

Field shapes come from the JSON schemas Astro generates. Those drop folders,
reference targets and image fields, which `posto_core::astro::config_source`
reads from the content config's source. It follows names, imports and the
site's own functions with `posto_core::js::eval`, and recognizes when it can't
tell. The result is `posto_core::astro::content_config::ContentConfig`.

Posto doesn't run the config. That would only add what depends on the
environment or on a loader Posto doesn't know, would execute the site's code to
show a form, and couldn't work on mobile. A `path` in `.posto/` says where such a
collection is.

## Hugo

`project::hugo` reads the config as Hugo merges it, and derives a collection for
each section, the pages in none (`_pages`), the pages of sections (`_index`),
terms and data files. Text files beside a bundle's index are part of its
section, though Hugo calls them resources: people edit them.

Archetypes are evaluated in Rust (`hugo::archetype`), not with `hugo new
content`. That fails when any page of the site has an error, and leaves a
placeholder in the content folder when it does. Its tests compare with what Hugo
0.173 makes of the same template.

## Eleventy and Jekyll

Neither has schemas. `project::conventions` has what their adapters share: a
collection's fields and file names from its entries, references where every value
in use is an entry's key, and what a new entry has in common with its siblings.

`project::jekyll` follows Jekyll's own rules for which part a file has
(`JekyllSite::part`), which the routes use too. `project::eleventy` reads the
config and JavaScript data files with `js::eval`. Its collections are folders,
because a file's place is what a sidebar and new entries need, while Eleventy
goes by tags. They have the tag's name where a data file gives it to all of the
folder.
