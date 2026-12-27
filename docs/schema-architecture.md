# Site schemas and framework adapters

How Posto learns what a site contains, and what a framework has to provide.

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
- **Knowledge of frameworks and libraries lives in `project`.** Each has a folder
  in `posto_core::project`, with its config, content, routes, layout and server,
  as far as it has those. The rest of the code asks a `Project`. None of it asks
  which framework or library a site has, or assumes `public/`, `src/content` or
  Node. What several frameworks do
  is in `project::conventions`, or a property that they set. `mdx/` and
  `js/` do know the syntax of `.astro` files.

## A site is a framework and content sources

- A **framework** (`ProjectAdapter`) is how the site is built and served: static
  folders, routes, dev server, build output, address, packages.
- A **content source** (`ContentSource`) is what the entries are: collections,
  schemas, IDs, names, what new entries start with, body syntax, components.

Astro, Hugo, Eleventy, Jekyll and Zola are both, in one folder each. Next.js and
the like are only the first, and a content library is only the second. A site
can have any number of libraries.

`Project` (`project::site`) has the framework and the sources, and is the only one
to ask:

- What's about a file or an entry goes to the source that has its collection.
  `SiteConfig.sources` says which that is, for collections of libraries. One that
  isn't in it, such as what `.posto/` defines, and a file in no collection, are
  the framework's own source's. If the framework has none, there's a plain default:
  every template syntax is kept, with the component syntax of any library, and
  there are no IDs or names.
- What's about the site goes to the framework.
- What a change affects, what tools write, and the pages of entries are added up.
- What `.posto/` says of the site goes over all of that. `Project::layout`,
  `output_paths`, `site_address` and `dev_server` read it from the index themselves
  (`posto::site::SiteSettings`), and `file_routes` has the routes of collections in
  it. The framework can't be asked past its `Project`, so no caller can miss it.

**Names.** When two sources have a collection of the same name, the second gets
its source's name in front: `velite-posts`. The framework's own source is the
first, and libraries come in the order of `CONTENT_LIBRARIES`. `Project::joined`
renames it everywhere in that source's config, with references and the files that
diagnostics tell to write. All the rest of the code only sees the new name, and so
does `.posto/collections/velite-posts.json`. The site's own code has the old one,
which `SiteConfig::own_name` gives back, and `Project::entry_calls` translates.

A source that can't be read keeps what it said before, and the others are read
anew. In `settle`, what a source does to the collections of others is undone.

**Detection.** The framework with the strongest markers counts, but one that has
content goes before all app frameworks (`ProjectAdapter::precedence`), and Vite is
last, as others are built on it. Then every library is there whose markers are.
`project` in `.posto/index.json` names the framework, and doesn't change which
libraries there are. `ProjectInfo.sources` has the names of all sources. A site
where they change is opened again, as one with another framework is. The phones
hand the `ProjectInfo` back with their questions, which becomes a `Project`.

In a repository with several projects, a folder that's only known to use Vite
isn't offered, as packages do that too.

## Where a schema comes from

1. Each source's **derived config**, such as Astro's content collections. Those
   without schemas derive collections from their folder conventions.
2. **`.posto/`**, merged on top by collection name. It adjusts derived
   collections and defines collections the framework doesn't describe.
3. **Inference** from the open file's own values, for files in no collection.

## The model

`SiteConfig` holds `Collection`s. Mobile reads their JSON, so a renamed key has
to change in `packages/core/src/site/config.ts` too.

**Membership.** A collection is a base folder plus rules, not only a folder:

- `path`: the base folder, relative to the site.
- `include` / `exclude`: globs relative to `path`. Without `include`, every
  content file belongs. A glob can name other types, such as `*.yml`. Matching a file, listing the sidebar, media references
  and publishing all use one membership function.
- `layout`: `file` (one file per entry), `bundle` (`<entry>/index.md` with its
  images beside it) or `mixed` (either, as in Hugo). `indexName` is what that
  file is called where it isn't `index`, such as `+page` in SvelteKit
  (`Collection::is_index`, and `SiteLayout.index_names` for whoever only has a
  file's name). Entry IDs don't go by it: those are the framework's. An entry
  that is a folder is one row in the sidebar, and is renamed and deleted as one
  (`matching::bundle_folder`, `posto_engine::entry_files`). `dataFile` remains
  for many entries in one file.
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
the code `UNRESOLVED_COLLECTION`. A place in `.posto/` settles it, and with it
the references to the collection.

**What depends on a place** isn't settled before `.posto/` is merged. Sources get
to do so afterwards (`ContentSource::settle`): which references have
entries to pick from, and which names new entries need. That a post needs a date
in its name goes by its folder, not by what its collection is called.

**Fields.** Known options are typed (`FieldOptions`), and unknown keys are kept.
A value whose shape the form can't edit has type `unsupported`: it's shown
read-only, never as an empty text box, and is kept as it is in the file. With
`options.unread`, that's because the site's source doesn't tell its type, which
`.posto/` can.

So is a value of another shape than its field's (`schema::misfits`): text where
the schema has a list of objects, or a list where it has text. A control for it
would be empty, and the first edit would write over what's there. Its error says
what it isn't, `Form::edit` and the like refuse to change it or anything in it,
and `Form::needs_raw` offers the raw file, also for one in a list item that's
closed. `null` and `""` have nothing to lose, so they aren't such values.

One value where a list of single values belongs is as good as a list of it
(`schema::list_items`), as in `tags: news`. It's shown as that list, and stays as
it is in the file until something in the list changes. Then it becomes
`tags: [news, "web"]`. With `options.words` the text has an item in each of its
words, which is how Jekyll reads `tags` and `categories` (`tags: a b`).

A `string` field with `options.types` also takes numbers or booleans, as a union
of those does. An edit keeps the kind a value has for as long as the text is one
of that kind (`schema::values::value_of_text`).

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

**An entry can be a data file.** `authors/jane.yml` is one just as
`authors/jane.md` is, whose fields are the whole file and which has no body.
`frontmatter::parse_entry` takes any entry's file apart by its name, and
`serialize_file` puts it together again, so the form, new files, renames,
references and publishing don't tell them apart. The text goes through the same
documents as frontmatter does. Two versions of one are merged by what they say
(`data_entries::whole_entry`), as merged lines can be no JSON at all. One that's no
object, or has a mistake in it, is listed and opens as text.

A collection has files of such a type, or of one Posto doesn't know (`*.svx`),
only where a glob names the type: `authors/**` means the Markdown that's there
(`matching::names_type`). Text of an unknown type has a form if it starts with
frontmatter, and opens as text otherwise. Not content, however wide the glob:
hidden files, images and the like, files that tools give a meaning
(`package.json`, lock files), and the framework's own config, by its markers
(`Project::settle`). A glob that names such a file means it. A new entry gets the
type that most of the others have (`new_file::usual_type`), unless `filename` says
which.

The metadata of an image library is in no collection (`matching::match_entry`),
and a collection that is one isn't in `SiteConfig.content`. The media views have
it, and references to it are its own. `collection_schemas` does have its fields.

**Entries of data files.** Whether entries go by a key, an ID or their place
(`DataFile.positional`) follows from the file, also for one that `.posto/`
describes: records in a list that don't all have an `id` or `slug` of their own go
by place. An empty list goes by the fields it's to have. TOML has no lists at the
top, so the only list in a file counts as well. A new entry gets an ID only where
the others have one, under the same key. `posto::places` settles this when the
schemas are read, and reports the places that aren't there.

A place in a file isn't an entry: a pull, another
editor or a delete can put another one there. Whoever holds on to an entry has a
`DataEntryRef`, with its ID or, in a list without IDs, a fingerprint of its
content. `project::entry_identity` finds it in the file as it is right before
every write, wherever it moved to, and says so when it's gone or could be more
than one. Then nothing is written. The open entry is followed from one version of
the file to the next by `CurrentFile`, which also knows what its own saves did.
Changes on both sides are merged by entry (`project::entry_merge`), as lines of
one entry can read like those of the next. "Keep my version" keeps the values the
user edited. An entry that was removed stays removed, and the user is told.
What rewrites whole files, such as publishing and moving media, checks that the
file is still the one it read. Phones ask Rust the same (`mobile::entries`):
JavaScript hands back the `DataEntryRef` and the text that has it there, and
never looks an entry up itself.

An edit changes what it names and nothing else, so a YAML alias of a value that
changes gets its old value written out.

**Unions.** The fields of one branch carry `options.when`, a sibling field and
the values that pick the branch. Two branches may have a field of the same name,
so look fields up with the record they're in (`field_applies`). Another branch
that's picked leaves the values of the one before in the file, where the form
doesn't show them.

**Blocks** (`type: "block"` in `.posto/`) are a union whose object has
`options.blockKey`, the field that picks the branch. Each field belongs to one
kind, for every kind to keep its own order. Unlike in other unions, a block of a
kind that isn't listed is only shown, and never written or checked
(`schema::misfits_one`), as nobody knows what it holds. A new block starts
as the first kind. It starts over as another for as long as it has nothing but
what the kind before started with (`Form::restart_block`).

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
guessed for it, except for how files there are named and laid out, unless
`filename` or `layout` says so. Globs that name some of the folders in a place
only replace the guesses for those. What it says of an inferred field goes over
all of the guess.

`schema::usage` makes those fields. `FieldUsage` counts what a sample of at most
300 entries has under each key, and a key becomes a field if a template for new
entries has it, the framework knows it, or more than one in ten entries use it.
A third of the sample are the newest entries, by the day in their path or their
front matter, as a new one will be like those. The others are from all over the
collection, at uneven steps, so that no pattern in it is missed.
`fields_in` then fits the fields to one file: a value of another kind gets a
field of its own kind, or an `unsupported` one, and so does a key that only this
file has.

**Suggestions.** `options.suggestions` are values other entries have, such as
tags. Any other is valid too, unlike in a `select`.

**Languages.** `SiteConfig.languages` has the site's languages, each with its
folder if it has one. Translations stay together in the sidebar and on renames.

## `.posto/`

JSON, tolerant of mistakes, unknown keys preserved on write. Its aim is that a
site of any framework can be described completely, and that what's written today
still means the same later.

`.posto/index.json`:

```json
{
  "version": 1,
  "project": "hugo",
  "collections": { "order": ["posts", "authors"] },
  "site": {
    "static": [{ "path": "assets", "url": "/assets" }],
    "output": ["www"],
    "base": "/docs",
    "address": "https://example.com"
  },
  "languages": [{ "code": "en" }, { "code": "fr", "folder": "content/fr" }],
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
there is). On a derived collection they replace the location. They exclude each
other: more than one is reported, and the first of these counts, also when it has
a mistake in it.

```json
{
  "displayName": "Posts",
  "path": "content/posts",
  "include": ["**/*.md"],
  "exclude": ["**/_index.md"],
  "layout": "bundle",
  "route": "/{lang}/blog/{path}",
  "fields": {
    "title": { "type": "string", "label": "Title", "required": true },
    "status": { "type": "select", "options": { "values": ["draft", "live"] } },
    "seo": { "type": "object", "fields": { "title": { "type": "string" } } },
    "sections": {
      "type": "block",
      "list": true,
      "blockKey": "type",
      "blocks": {
        "hero": { "label": "Hero", "fields": { "title": { "type": "string" } } },
        "quote": { "fields": { "text": { "type": "text" } } }
      }
    },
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

**The site.** `site.static`, `site.base`, `site.address` and `languages` replace
what the framework says, and `site.output` adds to it. A base path is only used
where the framework has a use for it (`ProjectAdapter::base_use`): some add it to
addresses in a text themselves, and Zola's server leaves it out. The first
language is the default.

An output folder isn't listed, watched or published, so a wrong one would hide
content or leave it out of the site. One that is the site, or that has a collection,
a static or media folder, the site's schemas or `.posto/` in it is reported and not
followed (`project::described`). That takes the sites' collections, which are only
read for this when there is a `site.output`. Where a generic site has its static
files is a guess, and gives way.

**Routes.** `route` is a template for the page that an entry makes, or `false`. It
goes over all that the framework and its list of pages say of the collection's
entries. A route is never certain, so it's used once the dev server has served it.
Links to a page do follow a renamed entry by it, as it was told and not guessed.

- `schema::route` has the tokens. A bare name is one of those, so that new ones can
  come later: a field is always `{fields.x}`. A template with a mistake says nothing.
- `{path}` is without extension, language and index name (`schema::languages`),
  `{name}` its last part and `{folder}` the rest. `{id}` is what references have,
  and `{lang}` is empty for the default language.
- What isn't known gives no route: a field without a value, a date that isn't one,
  frontmatter that can't be read, or a value that `|slug` leaves nothing of. An empty
  part of a path does no harm, and leaves no double slash.
- Entries of a data file have routes too, but no path of their own.
- Entries with one address have `FileRoute.shared`. Then nobody knows which file a
  page is from, and links to it are only reported. The notice comes once for each
  collection, from the routes themselves (`Schemas::check_routes`), as it changes
  with the entries.

**Filters.** `schema::template` has the tokens of all templates but those for labels
and references: `|slug`, `|unnumbered`, `|year`, `|month` and `|day`, applied in
order. An unknown one leaves the token as it is, except in a route, where it's a
mistake. `packages/core/src/site/config.ts` has the same for forms on phones.

**Dots.** A key in `fields` is the field's own name, dots and all, and the fields
of an object are only in its `fields`. A dotted key that could be meant as a path
is reported, with how to write that. In templates and `sort`, a dot leads into an
object unless a field has that whole name. `schema::names` has both: `value_named`
and `field_named` for templates, which all expanders use, and `field_key`, which
is what `Collection.field_schemas` goes by. A caller that changes a field passes
the names of the objects it's in and its own, never a dotted path.

`frontmatter` decides for new files, whatever format the ones beside them have:
someone who sets it means it, and a site that mixes formats while it moves to one
needs it. Without it, a new file follows its collection.

**Writing.** Posto only writes a file in `.posto/` that it can give back whole.
One that isn't valid JSON, has a key twice, or has something else where the edit
goes is left alone, and the user is told why. The writers in `posto::config` take
a `PostoFile`, which has the index too, and refuse by themselves. Phones have
`posto_engine::mobile` read, change and write the file.

**Version.** `version` in the index goes for all of `.posto/`; a collection's file
can have its own. `POSTO_CONFIG_VERSION`, now 1, is the newest this Posto knows. A
file without a version or with a lower one is of version 1, and gets the number
when Posto changes the index for another reason. The number only goes up when an
older Posto would damage a file or misread it. New keys alone don't raise it.

A file with a higher one is read as well as possible and never written. One
diagnostic says so, and nothing else in it counts as a mistake, as it may be right
there. When the index is newer, or can't be read, no file in `.posto/` is written.

Mistakes become diagnostics that name the file and key. `posto_engine::notices`
lists them for every app, with a schema or setting that can't be read. The sidebar
has one row that opens them, for everyone: who writes these files by hand needn't
be in developer mode. Only what nothing in the site needs fixing for is
`technical`, and left to that mode. Checks that look at the site's files are in
`posto::places`, and list a folder only when two collections share it. The JSON Schemas in
`crates/posto-core/schemas` are both what editors complete from and what
`posto::check` walks, so a new key goes there first. A test checks that the
parser reads every key they offer.

## What an adapter provides

`ProjectAdapter` and `ContentSource` have a default for all that most don't need.
The lists in `project::registry` are the only ones. A test checks the names in
`posto-index.schema.json` and `packages/core/src/project/project.ts` against them.

To add a **framework with content**:

1. Write its folder, and name the module in `project/mod.rs`. One type implements
   both traits, and `ProjectAdapter::content` gives itself.
2. Import its adapter in `project/registry.rs` and add it to the list there.
3. Add its name to those two files, and a page to `apps/docs`.

`zola/` is a small one to start from. Two limits to know of: a page's own files
are either beside its `index` or not told apart from others (`EntryLayout`), and
frontmatter is YAML, TOML or JSON at the top of the file.

To add an **app framework**, add a row to `project::app_frameworks`, and do 2 and 3
with the page they share. A row has the markers, the static folder, the settings
that move it or the site, what's written, and a command for a site without a script.

To add a **content library**:

1. Write its folder with a `ContentSource`, and name the module in
   `project/mod.rs`. It needs a `name`, `markers`, `load_derived_config`,
   `body_syntax` and `capabilities`, and what a change affects
   (`content_invalidations`).
2. Add it to `CONTENT_LIBRARIES` in `project/registry.rs`.
3. Say in `apps/docs` that it's read.

It uses its own names for collections and never looks at others'. Its config has no
`media` unless it has folders of its own for that.
`velite/` and `content_collections/` are small ones to start from, and
`posto-core/tests/support/notes_source.rs` is one that only the tests have.

What each has to say. Of a framework:

- **Markers** (`markers`): the files, folders and packages its sites are
  recognized by. Libraries have them too. Of a file whose name others use too, it
  says whether one is its own: a `config.toml` with a `base_url` is Zola's, and
  otherwise Hugo's. An app framework's package only counts with a script that
  runs it, as libraries for it depend on it too. Finding projects, watching them
  and invalidation all use these. `own_folders` are those that can look like sites of their own, such as
  `themes/`.
- **Invalidation:** what to read again after a change, as globs relative to the
  site. `posto_engine::changes::affected_by` adds Posto's own rules, on desktop
  and phones alike.
- **Layout** (`SiteLayout`): the static folders and the public URL of each
  (Astro `public/`, Hugo `static/`, what Eleventy copies, Jekyll's whole site),
  source media folders, the base path that references need, whether a page
  has the files beside its `index`, and whether an `_index` file is the page of
  its section. `reference` turns a file into what a
  document writes for it, and `files_at` turns an address into the files it can
  be. No layout has a folder the build writes. Those are listed apart: they're
  skipped when listing and watching, and not published unless the site commits
  them.
- **Dev server:** the command, the tools it needs and the path the site's pages
  are under. Only a site whose tools include Node is asked to install Node.
- **Routes:** which page each file makes, by the framework's conventions
  (`file_routes`), and the command with which the framework lists its pages
  itself, where it has one (`page_list`). `RouteIndex` joins the two and looks
  up pages by file and files by page. A route that isn't certain is only used
  once the dev server has served it.
- **Address:** what the config says the site's public address is, and the static
  folders, which can have a `CNAME`.
- **Packages:** folders with themes and the like (`package_folders`). What's in
  a repository of its own, or ignored by the site's, isn't listed.

And of a content source:

- **Derived config**, and `settle` for what depends on `.posto/` too.
- **Schema files** (`schema_sources`), with the folder that generated ones are in,
  if there is one.
- **Entry IDs**, for references. An `EntryFile` has the path, the
  values and the site's config, with `name_languages`: without French, the dot in
  `first.fr.md` is the name's own, as in `node.js.md`. `EntryIdSource::unique` is
  what no two entries can share, which isn't always the ID: Hugo's `first.md` and
  `first.fr.md` are one page in two languages. `new_file::same_entry` goes by it
  whenever an entry gets a name.
- **Frontmatter** isn't up to adapters, except for the format that new files
  have without others to go by (`SiteConfig.usual_frontmatter`). Posto parses
  YAML (`---`), TOML (`+++`) and JSON, remembers which one a file used, and
  writes the same one back. Eleventy's `---js` is kept as it is. Of a plain
  object the values are read (`FrontMatter::read`), and one that's also JSON is
  edited as that. `FrontMatter.unread` says that there's a block whose values
  aren't known, so that no address is worked out without them.
- **Body syntax:** which template syntax to keep verbatim (`{{ }}`, `{% %}`,
  Hugo shortcodes) and which component syntax can be edited as blocks (JSX in
  MDX, shortcodes). It depends on the file's collection as well as its extension,
  and can on the site's files. Syntax that Posto doesn't know at all, such as
  `::card` in MDC, is an `UnknownSyntax`: patterns for where it starts and ends, by
  which the desktop and the phones keep it byte for byte and show its source.
- **Base path:** whether the source puts the site's base path before the images of a
  document (`adds_base`), whatever the framework does (`base_use`).
- **Components:** the ones a document can use, with their props as fields.
  Astro's come from component files, Hugo's from shortcode templates, and
  Eleventy's from the functions its config adds. `project::js_components` reads
  JavaScript modules. Posto reads these and never runs them.
- **Page names** (`page_names`): how the framework's own links name a page, such
  as `ref "posts/first"`. `posto_engine::page_links` has links follow a renamed
  page by these, by its file's path, and by its address. Only what names the page
  exactly is changed. The rest is reported before the rename. An address that a
  redirect leads away from stays (`posto_engine::redirects`). References follow
  in the same step (`posto_engine::entry_references`), by their field's
  collection and scheme, unless an entry that stays has the same value.
  `EntryIdSource::calls` finds the entries that a site's code asks for.
- **New entries:** a collection's filename template says where they go, which
  can be a folder (`{primary}/index.md`), and `starting_content` what's in them.
  `entry_name` can keep a part of a name that means something.
- **For a library**, also the pages that its conventions make (`entry_routes`) and
  what it writes (`generated_paths`). What it needs to know again for the address
  or ID of an entry is in `Collection.pages`: a folder of the site, and what the
  addresses of its pages start with. A collection that `.posto/` moves isn't in that
  folder any more, so nothing is claimed for it.

`ProjectIo::front_matter` is how adapters read entries. The desktop remembers
what it read until the file changes, so deriving fields, listing files and
finding routes parse each file once.

Skipped folders have one definition too, `project::folders`. `node_modules` is
skipped anywhere, and `build`, `dist` and the like only where a project has its
own files, unless its framework has pages there (`has_pages_in`). Deeper down
they're content.

## Schemas in a config

`project::schemas` has what Astro and the content libraries share: what a config
says of a collection (`content_config`), the fields of a JSON Schema
(`json_schema`), what the source leaves open (`source_schema`), and the notices
about that (`fields`). `entries` tells which files make a collection, data files as
well as text, and `library` builds a library's collections from all of it. Image
libraries are Astro's idea: a collection of a content library never is one.

Libraries have no references of their own. A field in `.posto/` whose `value` is
`{id}` stores an entry's ID as its source has it (`IdScheme::Framework`), as Astro's
references do.

`posto_core::zod` reads the schemas. Through `zod::Framework` a library says which
packages have zod, what its own functions stand for (`schema`), and which methods it
adds (`method`). Functions of a package that only make or pass on zod's schemas are
easier to write as that: a library gives `js::modules::Modules` a short source of
its own for the package. A package's code is never read from the site.

## Astro

Field shapes come from the JSON schemas Astro generates. Those drop folders,
reference targets and image fields, which `posto_core::project::astro::config_source`
reads from the content config's source. It follows names, imports and the
site's own functions with `posto_core::js::eval`, and recognizes when it can't
tell. The result is `posto_core::project::schemas::content_config::ContentConfig`.

A site that Astro hasn't run for has no generated schemas, as a fresh clone on a
phone does. Then `posto_core::zod` reads them from the source too. It makes the
JSON Schema that Astro would, so `json_schema` turns either into fields. Which
one zod 3 or 4 makes goes by the site's `package.json`. `tests/astro_zod.rs`
compares the two for what Astro 5, 6 and 7 really wrote for the configs in
`fixtures/astro-versions` and `fixtures/astro-zod`; run `astro sync` on those
again for a new version. The reader isn't Astro's: a framework says through
`zod::Framework` which packages have zod, and what its own helpers stand for.

What the source doesn't tell is `x-unknown` in that JSON Schema, which becomes
an `unsupported` field, and `x-unread` where only a rule, a default or some
fields aren't known. A spread or `.merge()` of something unknown can replace any
field before it, so those are unknown as well. Diagnostics name all of these.

Where both exist, the generated schema stands. `source_schema` compares the names
of their fields, and says when the generated one is plainly older. It says
nothing about what the source leaves open.

Posto doesn't run the config. That would only add what depends on the
environment or on a loader Posto doesn't know, would execute the site's code to
show a form, and couldn't work on mobile. A `path` in `.posto/` says where such a
collection is. Code in packages isn't followed either: the diagnostic names the
package and the `.posto/` file to write.

An entry's `slug` is its whole ID, whatever folder it's in, in a data file as well.
A collection of `type: "data"` has its files' paths as they're written instead
(`Collection.plain_entry_ids`). Collections without a
loader differ (`astro::config::OldIds`): before Astro 6 an entry's `id` is its
file, while its `slug` is what other IDs are. Later, with
`legacy.collectionsBackwardsCompat`, the file is the ID of an entry without a
`slug`.

## Hugo

`project::hugo` reads the config as Hugo merges it, and derives a collection for
each section, the pages in none (`_pages`), the pages of sections (`_index`),
terms and data files. Text files beside a bundle's index are part of its
section, though Hugo calls them resources: people edit them.

Routes follow Hugo's own rules (`hugo::routes`, `hugo::permalinks`), which its
tests take from what Hugo 0.173 lists. An address that depends on what Posto
can't tell gives no route, until Hugo has listed its pages.

Archetypes are evaluated in Rust (`hugo::archetype`), not with `hugo new
content`. That fails when any page of the site has an error, and leaves a
placeholder in the content folder when it does. Its tests compare with what Hugo
0.173 makes of the same template.

## Zola

`project::zola` was written to try the interface, and is a full adapter. Its
sections are folders, as Hugo's are, but it has no archetypes, cascades or
mounts, so it doesn't share Hugo's code for content. Zola passes over pages that
lack what their section sorts by, which `starting_content` and the routes know.

## Nuxt Content

`project::nuxt_content` reads `content.config.ts`, and those of the layers in the
site. `paths` has the rules by which Nuxt Content makes a path of a file's name,
npm `slugify` included. That path is an entry's ID, as `queryCollection().path()`
asks for it, and the address of its page, which is never certain: a page is there if
the site's components show it. Nuxt Content takes what's before the first `*` of a
glob for a folder, and finds nothing where it isn't one.

Nuxt Content doesn't check files, so a schema's `required` only says what the site
counts on. It isn't for what Nuxt Content fills in itself, such as the title.
`navigation` is a switch or an object. It's marked `inferred`, which fits it to each
file.

Its own docs, and those of Nuxt and Nuxt UI, were read and saved as a test: Posto's
patterns for MDC take the same blocks as `remark-mdc`.

## Content Collections and Velite

`project::content_collections` and `project::velite` have a file each, as neither has
conventions for pages. An entry's ID is what they call its path: without the
extension, and without the `index` of a folder (`entry_ids::STEM_ENTRY_IDS`).

Velite has a zod of its own, version 3 with more to it. What it fills in for a file
isn't in a form (`x-computed`). It leaves out an entry whose `s.image()` has an
address, so such a field has a media folder of the library's own, whose images are
named by their path from the document. Media that a library names come after the
site's.

## Fumadocs

`project::fumadocs` reads collections from `source.config.ts` and, as newer versions
have them, from modules in `lib`. Files called `meta.json` order and name the pages
of their folder. Nothing opens them, as a collection of entries that are all called
the same would only be in the way. One of `type: 'meta'` with a folder of its own has
the site's data, and is like any other.

The addresses of pages follow from their files and from the `baseUrl` that a module
gives to `loader()`. They're only claimed where nothing else has a say in them, such
as languages, and never certain.

## Eleventy and Jekyll

Neither has schemas. `project::conventions` has what their adapters share: a
collection's fields and file names from its entries, references where every value
in use is an entry's key, and what a new entry has in common with its siblings.

`project::jekyll` follows Jekyll's own rules for which part a file has
(`JekyllSite::part`), which the routes use too. `project::eleventy` reads the
config and JavaScript data files with `js::eval`. Which config that is, and what
goes over it, comes from the command line in the site's scripts
(`eleventy::config::Given`). The preview, the list of pages and the layout all
use that one reading. A config that Eleventy won't read, or that Posto can't,
gives a diagnostic. Its collections are folders,
because a file's place is what a sidebar and new entries need, while Eleventy
goes by tags. They have the tag's name where a data file gives it to all of the
folder.

`project::data_files` has the data folders of these and of Hugo. A file is a
collection of its records, or one entry. A folder with at least three files that
are one record each, with keys in common, is a collection with an entry for each.
Folders that aren't sure to be that stay as they were: a collection for each
file, and none for more than twelve.

## Not planned

- Running a site's config.
- Adapters outside of Posto's own code. `.posto/` is how a site describes a
  framework that Posto doesn't know.
- Editing Markdoc, MDC or Svelte components as blocks. They're kept verbatim.
