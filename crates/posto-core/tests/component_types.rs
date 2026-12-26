//! Reading an Astro component's props the way TypeScript does: comments,
//! function types, aliases across files, and types that can't be found.

mod project_support;

use posto_core::project::adapter::{ComponentFields, ComponentRef};
use posto_core::project::astro::ASTRO_ADAPTER;
use posto_core::project::content_source::ContentSource as _;
use posto_core::Field;
use project_support::MemoryIo;
use serde_json::Value;

const CARD: &str = "/site/src/components/Card.astro";

fn load(files: &[(&str, &str)], script: &str) -> ComponentFields {
    let source = format!("---\n{script}\n---\n<slot />");
    let mut io = MemoryIo::new(files.iter().copied());
    io.files.insert(CARD.into(), source);
    let component = ComponentRef {
        name: "Card".into(),
        path: CARD.into(),
        export: None,
    };
    let blocks = ASTRO_ADAPTER.capabilities().component_blocks.unwrap();
    let fields = blocks.component_fields(&component, &io, None);
    fields.unwrap().expect("fields")
}

/// `name: control` for each prop, with `?` for optional ones, a select's
/// values, and how a prop without a control is edited.
fn summary(fields: &[Field]) -> Vec<String> {
    let one = |field: &Field| {
        let options = &field.options;
        let kind = match &options.values {
            Some(values) => values
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("|"),
            _ if options.mdx_raw_type.is_some() => match options.mdx_text {
                Some(true) => "(text)".into(),
                _ => "(expression)".into(),
            },
            _ => match &field.fields {
                Some(children) => format!("{{{}}}", summary(children).join(", ")),
                None => field.kind.clone(),
            },
        };
        let optional = if field.required == Some(true) {
            ""
        } else {
            "?"
        };
        let list = if field.is_list() { "[]" } else { "" };
        format!("{}{optional}: {kind}{list}", field.name)
    };
    fields.iter().map(one).collect()
}

fn codes(loaded: &ComponentFields) -> Vec<&str> {
    loaded.diagnostics.iter().map(|d| d.code.as_str()).collect()
}

fn check(files: &[(&str, &str)], script: &str, expected: &[&str]) {
    let loaded = load(files, script);
    assert_eq!(summary(&loaded.fields), expected, "{script}");
    assert_eq!(codes(&loaded), [""; 0], "{script}");
}

#[test]
fn comments_functions_and_layout_hide_nothing() {
    check(
        &[],
        "interface Props {\n  /** The card's title */\n  title: string; // don't\n  /* it's */ size?: number\n}",
        &["title: string", "size?: number"],
    );
    check(
        &[],
        "interface Props {\n  onPick?: () => void;\n  title: string;\n  size?: number;\n}",
        &["onPick?: (expression)", "title: string", "size?: number"],
    );
    check(
        &[],
        "interface Props {\n  variant:\n    | 'primary'\n    | 'secondary';\n  title: string;\n}",
        &["variant: primary|secondary", "title: string"],
    );
    check(
        &[],
        "type Size = 'sm' | 'lg'\ninterface Props {\n  size: Size\n  sizes?: Size[]\n  'aria-label'?: string\n}",
        &["size: sm|lg", "sizes?: sm|lg[]", "aria-label?: string"],
    );
    // Astro takes white space and comments before the fence.
    let io = MemoryIo::new([(
        CARD,
        "\n<!-- hi -->\n--- \ninterface Props { a: string }\nif (!a) return Astro.redirect('/');\n---\n<b/>",
    )]);
    let card = ComponentRef {
        name: "Card".into(),
        path: CARD.into(),
        export: None,
    };
    let blocks = ASTRO_ADAPTER.capabilities().component_blocks.unwrap();
    let fields = blocks.component_fields(&card, &io, None).unwrap().unwrap();
    assert_eq!(summary(&fields.fields), ["a: string"]);
}

#[test]
fn interfaces_intersections_and_utility_types_combine() {
    check(
        &[],
        "interface Base { id: string; note?: string }\ninterface Props extends Omit<Base, 'note'> { title: string }\ninterface Props { more?: boolean }",
        &["title: string", "id: string", "more?: boolean"],
    );
    check(
        &[],
        "type Base = { id: string; size: 'a' | 'b' };\ntype Props = Partial<Base> & { title: Base['size']; kind: Exclude<Base['size'], 'a'> };",
        &["id?: string", "size?: a|b", "title: a|b", "kind: b"],
    );
    check(
        &[],
        "type Props = { kind: 'image'; src: string } | { kind: 'text'; text: string };",
        &["kind: image|text", "src?: string", "text?: string"],
    );
    check(
        &[],
        "const sizes = ['sm', 'lg'] as const;\nconst tones = { calm: 1, loud: 2 };\ntype Box<T, U = string> = { value: T; note: U };\ninterface Props { size: (typeof sizes)[number]; tone?: keyof typeof tones; box: Box<number>; wide: string & {}; alt: string | never }",
        &["size: sm|lg", "tone?: calm|loud", "box: {value: number, note: string}", "wide: string", "alt: string"],
    );
    // Types that contain or multiply themselves end.
    let doubling: String = (1..40)
        .map(|n| format!("type T{n} = {{ a: T{}; b: T{} }};\n", n - 1, n - 1))
        .collect();
    let script = format!("type T0 = string;\n{doubling}type Tree = {{ children: Tree[] }};\ninterface Props {{ tree: Tree; big: T39; title: string }}");
    let loaded = load(&[], &script);
    assert_eq!(loaded.fields.len(), 3);
}

#[test]
fn types_are_found_across_files() {
    let files = [
        (
            "/site/tsconfig.json",
            "{\n  // comments and trailing commas\n  \"extends\": [\"astro/tsconfigs/base\", \"./config/paths\"],\n}",
        ),
        (
            "/site/config/paths.json",
            r#"{"compilerOptions": {"baseUrl": "..", "paths": {"@/*": ["src/*"], "@lib": ["src/lib/index.ts"]}}}"#,
        ),
        (
            "/site/src/types.ts",
            "import { sizes } from './lib';\nexport type Tone = 'x' | 'y'\nexport type Size = (typeof sizes)[number];\nexport default interface Meta { alt: string }",
        ),
        (
            "/site/src/lib/index.ts",
            "export * from './deep.js';\nexport { type Tone as Mood } from '../types';\nexport const sizes = ['s', 'm'] as const;",
        ),
        ("/site/src/lib/deep.ts", "export interface Deep { n: number }"),
        (
            "/site/src/components/Other.astro",
            "---\nexport interface Item { label: string }\n---\n<b/>",
        ),
    ];
    check(
        &files,
        "import type { Tone } from '@/types';\nimport { type Tone as T2, type Size } from '../types';\nimport type Meta from '../types';\nimport type { Deep, Mood } from '../lib';\nimport type * as Lib from '@lib';\nimport type { Item } from './Other.astro';\ninterface Props { tone: Tone; t2: T2; size: Size; meta: Meta; deep: Deep; mood: Mood; ns: Lib.Deep; items: Item[]; base: import('src/types').Tone }",
        &[
            "tone: x|y",
            "t2: x|y",
            "size: s|m",
            "meta: {alt: string}",
            "deep: {n: number}",
            "mood: x|y",
            "ns: {n: number}",
            "items: {label: string}[]",
            "base: x|y",
        ],
    );
    check(
        &[("/site/src/props.ts", "export interface Props { a: string }")],
        "import type { Props as Shared } from '../props';\ntype Props = Shared;",
        &["a: string"],
    );
    check(
        &[("/site/src/props.ts", "export interface Props { a: string }")],
        "import type { Props } from '../props';",
        &["a: string"],
    );
}

#[test]
fn types_that_are_not_found_take_text_and_say_so() {
    let loaded = load(
        &[],
        "import type { Size } from '@/types';\ninterface Props { size: Size; mix?: string | number; when: Date; any?: any; n: 1 | 2; both: Size[] }",
    );
    assert_eq!(
        summary(&loaded.fields),
        [
            "size: (text)",
            "mix?: (text)",
            "when: (expression)",
            "any?: (text)",
            "n: (expression)",
            "both: (expression)",
        ]
    );
    assert_eq!(codes(&loaded), ["component-type-not-found"]);
    assert!(loaded.diagnostics[0].message.contains("found: Size."));

    let loaded = load(
        &[],
        "import type { HTMLAttributes } from 'astro/types';\ntype Props = HTMLAttributes<'a'> & { label: string };",
    );
    assert_eq!(summary(&loaded.fields), ["label: string"]);
    assert_eq!(
        codes(&loaded),
        ["component-type-not-found", "component-props-partial"]
    );

    let loaded = load(&[], "interface Props { a: string");
    assert_eq!(codes(&loaded), ["component-not-parsed"]);
}

#[test]
fn collection_types_work_without_their_import() {
    let loaded = load(
        &[],
        "interface Props { id: CollectionEntry<'media'>['id'] }",
    );
    assert_eq!(codes(&loaded), [""; 0]);
    assert_eq!(summary(&loaded.fields), ["id: (expression)"]);
}

#[test]
fn defaults_decide_when_a_value_is_written_out() {
    let script = |read: &str| {
        format!("const OPEN = true;\ninterface Props {{ open?: boolean; tags?: string[] }}\n{read}")
    };
    // The field's default, and whether `false` and an empty list are written.
    let cases = [
        (
            "const { open = true } = Astro.props;",
            Some(true),
            true,
            false,
        ),
        (
            "const { open: isOpen = OPEN, tags = ['a'] } = Astro.props as Props;",
            Some(true),
            true,
            true,
        ),
        (
            "const props = Astro.props;\nconst { open = false, tags = [] } = props;",
            Some(false),
            false,
            false,
        ),
        ("const { open, tags } = Astro.props;", None, false, false),
        (
            "const open = Astro.props.open ?? true;",
            Some(true),
            true,
            false,
        ),
        (
            "const { open = isOpen() } = Astro.props;",
            None,
            true,
            false,
        ),
        ("const { ...rest } = Astro.props;", None, true, false),
    ];
    for (read, default, open, tags) in cases {
        let fields = load(&[], &script(read)).fields;
        assert_eq!(fields[0].default, default.map(Value::Bool), "{read}");
        let explicit = |field: &Field| field.options.mdx_explicit == Some(true);
        assert_eq!(
            (explicit(&fields[0]), explicit(&fields[1])),
            (open, tags),
            "{read}"
        );
    }
}

#[test]
fn components_are_listed_by_what_their_file_exports() {
    let io = MemoryIo::new([
        ("/site/src/components/3d-card.astro", "<b/>"),
        ("/site/src/components/button.tsx", "export function Button() {}\nexport const SIZES = 1;\nexport type ButtonProps = {};\nexport const ButtonGroup = () => <div />;"),
        ("/site/src/components/counter.jsx", "const Counter = () => <p>it's</p>;\nexport { Counter as default };"),
        ("/site/src/components/hooks.tsx", "export const useThing = () => 1;"),
        ("/site/src/components/Map.vue", "<template />"),
    ]);
    let blocks = ASTRO_ADAPTER.capabilities().component_blocks.unwrap();
    let listed = blocks.list_components("/site", &io).unwrap();
    let imports: Vec<_> = listed
        .iter()
        .map(|component| {
            blocks
                .import_for(component, "/site/src/pages/a.mdx", &component.name, &io)
                .unwrap()
        })
        .collect();
    assert_eq!(
        imports,
        [
            "import Component3dCard from '../components/3d-card.astro';",
            "import Map from '../components/Map.vue';",
            "import { Button } from '../components/button.tsx';",
            "import { ButtonGroup } from '../components/button.tsx';",
            "import Counter from '../components/counter.jsx';",
        ]
    );
    assert_eq!(
        blocks
            .import_for(&listed[2], "/site/src/pages/a.mdx", "Button2", &io)
            .unwrap(),
        "import { Button as Button2 } from '../components/button.tsx';"
    );
}

#[test]
fn a_folders_index_is_named_after_the_folder() {
    let io = MemoryIo::new([
        ("/site/src/components/Tabs/index.astro", "<slot />"),
        (
            "/site/src/components/media-player/index.tsx",
            "export default () => <video />;",
        ),
        ("/site/src/components/v1.5/index.vue", "<template />"),
        ("/site/src/components/index.astro", "<b/>"),
        // An import of the folder would find the other file.
        (
            "/site/src/components/Menu/index.jsx",
            "export default () => <nav />;",
        ),
        ("/site/src/components/Menu.ts", "export default 1;"),
    ]);
    let blocks = ASTRO_ADAPTER.capabilities().component_blocks.unwrap();
    let mut imports: Vec<_> = blocks
        .list_components("/site", &io)
        .unwrap()
        .iter()
        .map(|component| {
            blocks
                .import_for(component, "/site/src/pages/a.mdx", &component.name, &io)
                .unwrap()
        })
        .collect();
    imports.sort();
    assert_eq!(
        imports,
        [
            "import Index from '../components/index.astro';",
            "import MediaPlayer from '../components/media-player';",
            "import Menu from '../components/Menu/index.jsx';",
            "import Tabs from '../components/Tabs/index.astro';",
            "import V15 from '../components/v1.5/index.vue';",
        ]
    );
}

#[test]
fn braces_can_have_characters_of_more_than_one_byte() {
    use posto_core::mdx::scan_braces;
    let source = "{é /* } 日 */ + '}…'} b";
    assert_eq!(scan_braces(source, 0), Some(source.len() - 2));
}

#[test]
fn components_are_in_the_sites_own_source_folder() {
    let config = "export default { srcDir: new URL('./app', import.meta.url) };";
    let io = MemoryIo::new([
        ("/site/astro.config.mjs", config),
        ("/site/app/components/Card.astro", "<b/>"),
        ("/site/src/components/Old.astro", "<b/>"),
        ("/site/components/Shared.astro", "<b/>"),
    ]);
    let blocks = ASTRO_ADAPTER.capabilities().component_blocks.unwrap();
    let listed = blocks.list_components("/site", &io).unwrap();
    let names: Vec<_> = listed.iter().map(|component| &*component.name).collect();
    assert_eq!(names, ["Card", "Shared"]);

    let sources = ASTRO_ADAPTER.schema_sources("/site", &io).unwrap();
    let definitions = sources.definitions;
    assert!(definitions.contains(&"app/content.config.ts".to_string()));
    assert!(definitions.iter().all(|path| path.starts_with("app/")));
}
