// Inputs for the markdown parse/serialize golden fixtures. Every input runs in
// both modes unless it says otherwise; MDX constructs run in .md mode too so
// the fixtures show what plain-markdown files do with them.
//
// Everything here is synthetic. Constructs seen in real sites are imitated,
// never copied.

import type { CorpusCase, Mode, SlotSchema } from "./richtext-shared";

const cases: CorpusCase[] = [];
const names = new Set<string>();

function add(name: string, input: string | string[], extra: Partial<CorpusCase> = {}) {
  if (names.has(name)) throw new Error(`duplicate corpus case ${name}`);
  names.add(name);
  cases.push({ name, input: Array.isArray(input) ? input.join("\n") : input, ...extra });
}

const mdxOnly: Partial<CorpusCase> = { modes: ["mdx"] as Mode[] };

/* --- Paragraphs, breaks, whitespace -------------------------------------- */

add("empty", "");
add("only-newline", "\n");
add("only-spaces", "   ");
add("only-blank-lines", "\n\n\n");
add("paragraph", "Hello world");
add("paragraph-trailing-newline", "Hello world\n");
add("paragraph-trailing-two-newlines", "Hello world\n\n");
add("paragraph-leading-newline", "\nHello world");
add("paragraph-leading-blank-lines", "\n\n\nHello world");
add("paragraph-leading-spaces", "   Hello world");
add("paragraph-trailing-spaces", "Hello world   ");
add("paragraph-trailing-single-space", "Hello world ");
add("two-paragraphs", "First\n\nSecond");
add("three-paragraphs", "First\n\nSecond\n\nThird\n");
add("blank-lines-3", "First\n\n\nSecond");
add("blank-lines-4", "First\n\n\n\nSecond");
add("blank-lines-5", "First\n\n\n\n\nSecond");
add("blank-lines-8", "First\n\n\n\n\n\n\n\nSecond");
add("blank-lines-with-spaces", "First\n\n   \n\nSecond");
add("blank-lines-before-heading", "Para\n\n\n\n# Heading");
add("blank-lines-after-heading", "# Heading\n\n\n\nPara");
add("blank-lines-between-list-items", "- a\n\n\n\n- b");
add("blank-lines-trailing", "Para\n\n\n\n");
add("soft-break", "line one\nline two");
add("soft-break-three", "one\ntwo\nthree");
add("soft-break-leading-spaces", "one\n   two");
add("hard-break-two-spaces", "line one  \nline two");
add("hard-break-three-spaces", "line one   \nline two");
add("hard-break-backslash", "line one\\\nline two");
add("hard-break-html-br", "line one<br>line two");
add("hard-break-html-br-self-closing", "line one<br/>line two");
add("hard-break-html-br-spaced", "line one<br />line two");
add("hard-break-at-end", "line one  ");
add("hard-break-backslash-at-end", "line one\\");
add("hard-break-in-heading", "# Head  \ning");
add("hard-break-in-emphasis", "*a  \nb*");
add("hard-break-double", "a  \n  \nb");
add("crlf-paragraphs", "First\r\n\r\nSecond\r\n");
add("crlf-soft-break", "one\r\ntwo");
add("crlf-hard-break", "one  \r\ntwo");
add("crlf-list", "- a\r\n- b\r\n");
add("crlf-code", "```\r\ncode\r\n```\r\n");
add("cr-only", "one\rtwo");
add("tab-in-text", "a\tb");
add("tab-indented-paragraph", "\tindented code?");
add("tab-list", "-\tone\n-\ttwo");
add("tab-nested-list", "- a\n\t- b");
add("tabs-trailing", "text\t\t");
add("long-line", "word ".repeat(1200).trimEnd());
add("long-line-no-spaces", "x".repeat(5000));
add("long-paragraph-soft-breaks", Array.from({ length: 60 }, (_, i) => `line ${i}`).join("\n"));
add("many-paragraphs", Array.from({ length: 80 }, (_, i) => `Paragraph ${i}.`).join("\n\n"));

/* --- Headings ------------------------------------------------------------- */

for (let level = 1; level <= 6; level++)
  add(`atx-h${level}`, `${"#".repeat(level)} Heading ${level}`);
add("atx-h7-not-heading", "####### Seven");
add("atx-closing-hashes", "## Heading ##");
add("atx-closing-hashes-uneven", "# Heading #####");
add("atx-no-space", "#Heading");
add("atx-empty", "#");
add("atx-empty-h2", "## ");
add("atx-leading-spaces", "   ### Indented");
add("atx-trailing-spaces", "# Heading   ");
add("atx-with-marks", "## *Italic* **bold** `code` [link](/x)");
add("atx-escaped-hash", "\\# Not a heading");
add("atx-hash-in-text", "# C# and F#");
add("atx-trailing-hash-escaped", "# Heading \\#");
add("setext-h1", "Title\n=====");
add("setext-h2", "Title\n-----");
add("setext-h1-short", "Title\n=");
add("setext-multiline", "Line one\nLine two\n===");
add("setext-h2-after-para", "Para\n\nTitle\n---");
add("headings-sequence", "# One\n## Two\n### Three\nText");
add("heading-then-paragraph-no-blank", "# Heading\nParagraph");

/* --- Emphasis and inline marks ------------------------------------------- */

add("em-star", "*em*");
add("em-underscore", "_em_");
add("strong-star", "**strong**");
add("strong-underscore", "__strong__");
add("strong-em-triple", "***both***");
add("strong-em-triple-underscore", "___both___");
add("strong-in-em", "*a **b** c*");
add("em-in-strong", "**a *b* c**");
add("em-in-strong-underscore", "__a _b_ c__");
add("em-strong-adjacent", "*a***b**");
add("em-partial-overlap", "*a **b* c**");
add("intraword-underscore", "snake_case_name");
add("intraword-underscore-em-attempt", "foo_bar_baz");
add("intraword-star", "foo*bar*baz");
add("intraword-double-star", "foo**bar**baz");
add("em-spaces-inside", "* not em *");
add("em-unclosed", "*unclosed");
add("strong-unclosed", "**unclosed");
add("em-trailing-space-inside", "*em *text");
add("em-around-punctuation", '*"quoted"*');
add("em-across-soft-break", "*one\ntwo*");
add("strike-double", "~~strike~~");
add("strike-single", "~strike~");
add("strike-triple", "~~~strike~~~");
add("strike-with-em", "~~*both*~~");
add("strike-intraword", "a~~b~~c");
add("code-inline", "`code`");
add("code-inline-double-backticks", "``code with ` tick``");
add("code-inline-padded", "`` `tick` ``");
add("code-inline-spaces", "` a `");
add("code-inline-only-spaces", "`  `");
add("code-inline-with-stars", "`*not em*`");
add("code-inline-with-backslash", "`C:\\path\\`");
add("code-inline-with-html", "`<div>`");
add("code-inline-in-strong", "**bold `code` bold**");
add("code-inline-unclosed", "`unclosed");
add("code-inline-multiline", "`one\ntwo`");
add("marks-everything", "Plain *em* **strong** ***both*** ~~strike~~ `code` [link](/u) end.");
add("marks-mixed-link", "**[bold link](/x)** and [*em link*](/y)");
add("marks-code-in-link", "[`code` link](/x)");
add("marks-adjacent-strong", "**a****b**");
add("marks-em-then-text", "*a*b");
add("underline-html", "<u>underlined</u>");
add("mark-html", "<mark>highlight</mark>");
add("sub-sup-html", "H<sub>2</sub>O and x<sup>2</sup>");

/* --- Code blocks ---------------------------------------------------------- */

add("fence-plain", "```\ncode\n```");
add("fence-lang", "```js\nconst a = 1;\n```");
add("fence-lang-info", '```js title="x.js" {1}\nconst a = 1;\n```');
add("fence-tilde", "~~~\ncode\n~~~");
add("fence-tilde-lang", "~~~python\nprint(1)\n~~~");
add("fence-four-backticks", "````\n```\ninner\n```\n````");
add("fence-empty", "```\n```");
add("fence-empty-lang", "```ts\n```");
add("fence-blank-lines-inside", "```\na\n\n\nb\n```");
add("fence-trailing-blank-line-inside", "```\ncode\n\n```");
add("fence-leading-blank-line-inside", "```\n\ncode\n```");
add("fence-unclosed", "```\ncode without end");
add("fence-indented", "  ```\n  code\n  ```");
add("fence-with-backticks-inside", "```\nuse `x` here\n```");
add("fence-with-html", '```html\n<div class="a">x</div>\n```');
add("fence-with-jsx", "```jsx\n<Component prop={1} />\n```");
add("fence-with-markdown", "```md\n# Not a heading\n- not a list\n```");
add("fence-with-tabs", "```\n\tindented\n```");
add("fence-with-trailing-spaces", "```\ncode   \n```");
add("fence-then-paragraph", "```\ncode\n```\nAfter");
add("fence-between-paragraphs", "Before\n\n```\ncode\n```\n\nAfter");
add("fence-mermaid", "```mermaid\ngraph TD;\n  A-->B;\n```");
add("fence-unicode", "```\n日本語 🎉\n```");
add("indented-code", "    indented code\n    second line");
add("indented-code-tab", "\tcode with tab");
add("indented-code-after-para", "Para\n\n    code");
add("indented-code-blank-line", "    a\n\n    b");
add("indented-code-continuation-not", "Para\n    not code");

/* --- Block quotes --------------------------------------------------------- */

add("quote", "> quoted");
add("quote-multi-para", "> one\n>\n> two");
add("quote-lazy", "> lazy\ncontinuation");
add("quote-nested", "> outer\n>> inner");
add("quote-nested-spaced", "> outer\n>\n> > inner");
add("quote-no-space", ">tight");
add("quote-heading", "> # Heading\n> text");
add("quote-list", "> - a\n> - b");
add("quote-code", "> ```\n> code\n> ```");
add("quote-empty", ">");
add("quote-then-para", "> quote\n\npara");
add("quote-two-separate", "> one\n\n> two");
add("quote-with-marks", "> **bold** and *em*");
add("quote-hard-break", "> a  \n> b");

/* --- Lists ---------------------------------------------------------------- */

add("bullet-dash", "- one\n- two\n- three");
add("bullet-star", "* one\n* two");
add("bullet-plus", "+ one\n+ two");
add("bullet-mixed-markers", "- one\n* two\n+ three");
add("bullet-single", "- only");
add("bullet-empty-item", "-");
add("bullet-empty-item-middle", "- a\n-\n- c");
add("bullet-loose", "- one\n\n- two\n\n- three");
add("bullet-partly-loose", "- one\n- two\n\n- three");
add("bullet-multi-para-item", "- para one\n\n  para two\n- next");
add("bullet-soft-break-item", "- line one\n  line two");
add("bullet-lazy-continuation", "- line one\nlazy two");
add("bullet-hard-break-item", "- one  \n  two");
add("bullet-indented-marker", "  - indented");
add("bullet-nested", "- a\n  - b\n    - c\n- d");
add("bullet-nested-four-spaces", "- a\n    - b");
add("bullet-nested-loose", "- a\n\n  - b\n\n- c");
add("bullet-nested-ordered", "- a\n  1. one\n  2. two");
add("bullet-with-code", "- item\n\n  ```\n  code\n  ```");
add("bullet-with-indented-code", "- item\n\n        code");
add("bullet-with-quote", "- item\n  > quoted");
add("bullet-with-heading", "- # heading item");
add("bullet-with-image", "- ![alt](/a.png)");
add("bullet-with-html", "- <kbd>Ctrl</kbd> key");
add("bullet-then-para", "- a\n- b\n\nPara");
add("bullet-then-para-no-blank", "- a\nPara?");
add("bullet-two-lists", "- a\n\n\n- b");
add("bullet-changing-marker-splits", "- a\n+ b");
add("bullet-star-hr-ambiguity", "* a\n* * *\n* b");
add("ordered-dot", "1. one\n2. two\n3. three");
add("ordered-paren", "1) one\n2) two");
add("ordered-start-5", "5. five\n6. six");
add("ordered-start-0", "0. zero\n1. one");
add("ordered-same-number", "1. a\n1. b\n1. c");
add("ordered-out-of-order", "3. a\n1. b\n7. c");
add("ordered-large-start", "123456789. big");
add("ordered-loose", "1. a\n\n2. b");
add("ordered-nested", "1. a\n   1. b\n   2. c\n2. d");
add("ordered-nested-bullets", "1. a\n   - b\n   - c");
add("ordered-with-code", "1. step\n\n   ```sh\n   run\n   ```\n2. next");
add(
  "ordered-ten-items",
  Array.from({ length: 12 }, (_, i) => `${i + 1}. item ${i + 1}`).join("\n"),
);
add("ordered-interrupt-para", "Para\n1. list");
add("ordered-not-interrupt-para", "Para\n2. not list");
add("task-unchecked", "- [ ] todo");
add("task-checked", "- [x] done");
add("task-checked-upper", "- [X] done");
add("task-mixed", "- [ ] a\n- [x] b\n- plain");
add("task-ordered", "1. [ ] a\n2. [x] b");
add("task-nested", "- [ ] a\n  - [x] b");
add("task-empty", "- [ ]");
add("task-loose", "- [ ] a\n\n- [x] b");
add("task-no-space", "- [] not task");
add("deep-nesting", "- 1\n  - 2\n    - 3\n      - 4\n        - 5\n          - 6");

/* --- Thematic breaks ------------------------------------------------------ */

add("hr-dashes", "---");
add("hr-stars", "***");
add("hr-underscores", "___");
add("hr-spaced", "- - -");
add("hr-spaced-stars", "* * *");
add("hr-long", "----------");
add("hr-indented", "   ---");
add("hr-between-paras", "a\n\n---\n\nb");
add("hr-after-para-setext", "a\n---\nb");
add("hr-multiple", "---\n---\n---");
add("hr-at-start-and-end", "---\n\ntext\n\n---");

/* --- Links ---------------------------------------------------------------- */

add("link-inline", "[text](https://example.com)");
add("link-relative", "[text](/path/to/page)");
add("link-title-double", '[text](/u "Title")');
add("link-title-single", "[text](/u 'Title')");
add("link-title-paren", "[text](/u (Title))");
add("link-title-with-quote", '[text](/u "Say \\"hi\\"")');
add("link-angle-destination", "[text](</my path>)");
add("link-parens-in-url", "[text](https://en.wikipedia.org/wiki/Foo_(bar))");
add("link-spaces-encoded", "[text](/a%20b)");
add("link-empty-text", "[](/u)");
add("link-empty-url", "[text]()");
add("link-anchor", "[jump](#section)");
add("link-mailto", "[mail](mailto:a@example.com)");
add("link-query", "[q](/s?a=1&b=2)");
add("link-ref-full", "[text][ref]\n\n[ref]: https://example.com");
add("link-ref-collapsed", "[ref][]\n\n[ref]: https://example.com");
add("link-ref-shortcut", "[ref]\n\n[ref]: https://example.com");
add("link-ref-title", '[text][r]\n\n[r]: /u "Title"');
add("link-ref-case", "[Text][REF]\n\n[ref]: /u");
add("link-ref-undefined", "[text][missing]");
add("link-ref-definition-only", "[ref]: https://example.com");
add("link-ref-definition-unused", "Para\n\n[unused]: /u");
add("autolink-angle", "<https://example.com>");
add("autolink-angle-email", "<user@example.com>");
add("autolink-bare-url", "Visit https://example.com today");
add("autolink-bare-www", "Visit www.example.com today");
add("autolink-bare-email", "Mail user@example.com now");
add("autolink-bare-trailing-punct", "See https://example.com/path.");
add("autolink-bare-in-parens", "(https://example.com)");
add("link-with-marks-inside", "[**bold** and *em*](/u)");
add("link-nested-brackets", "[a [b] c](/u)");
add("link-escaped-brackets", "\\[not a link\\](/u)");
add("link-adjacent", "[a](/a)[b](/b)");
add("link-in-heading", "# [Home](/)");
add("link-followed-by-text", "[a](/a)text");
add("link-bullet-separator", "[Visit](https://example.com) • [Source](https://example.org)");
add("link-long-url-broken", "text [take a\nlook](https://example.com/" + "a".repeat(200) + ")");
add("link-javascript", "[x](javascript:alert(1))");
add("link-html-a", '<a href="/u">html link</a>');
add("link-html-a-target", '<a href="https://example.com" target="_blank" rel="noopener">ext</a>');

/* --- Images --------------------------------------------------------------- */

add("image-standalone", "![alt](/img.png)");
add("image-standalone-no-alt", "![](/img.png)");
add("image-title-double", '![alt](/img.png "Title")');
add("image-title-single", "![alt](/img.png 'Title')");
add("image-title-paren", "![alt](/img.png (Title))");
add("image-relative", "![alt](./img.png)");
add("image-parent-relative", "![alt](../assets/img.png)");
add("image-remote", "![alt](https://example.com/a.jpg)");
add("image-encoded-spaces", "![alt](/my%20image.png)");
add("image-angle-destination", "![alt](</my image.png>)");
add("image-alt-with-marks", "![*em* alt](/img.png)");
add("image-alt-with-brackets", "![a \\[b\\] c](/img.png)");
add("image-inline", "Text ![alt](/img.png) more");
add("image-inline-start", "![alt](/img.png) trailing text");
add("image-inline-end", "Leading text ![alt](/img.png)");
add("image-two-same-line", "![a](/a.png) ![b](/b.png)");
add("image-two-adjacent", "![a](/a.png)![b](/b.png)");
add("image-two-soft-break", "![a](/a.png)\n![b](/b.png)");
add("image-two-blocks", "![a](/a.png)\n\n![b](/b.png)");
add(
  "image-four-blocks",
  "![one](/one.jpg)\n\n![two](/two.jpg)\n\n![three](/three.jpg)\n\n![four](/four.jpg)",
);
add("image-linked", "[![alt](/img.png)](/target)");
add("image-ref", "![alt][img]\n\n[img]: /img.png");
add("image-ref-collapsed", '![img][]\n\n[img]: /img.png "T"');
add("image-ref-shortcut", "![img]\n\n[img]: /img.png");
add("image-in-list", "- ![a](/a.png)\n- ![b](/b.png)");
add("image-in-quote", "> ![a](/a.png)");
add("image-in-heading", "# ![logo](/logo.png) Title");
add("image-trailing-spaces", "![alt](/img.png)   ");
add("image-leading-spaces", "  ![alt](/img.png)");
add("image-html", '<img src="/a.png" alt="A">');
add("image-html-self-closing", '<img src="/a.png" alt="A" />');
add("image-html-inline", 'Text <img src="/a.png"> text');
add("media-pick-image", "![Summer photo](/images/photo.jpg)");
add("media-pick-link", "[guide.pdf](/downloads/guide.pdf)");
add("media-pick-audio", '<audio controls src="/media/theme.mp3"></audio>');
add("media-pick-video", '<video controls src="/media/trailer.mp4"></video>');
add("media-pick-video-trailing", '<video controls src="/media/trailer.mp4"></video>\n\n');
add("media-drop-between", "Before\n\nAfter");

/* --- Tables (no table extension) ----------------------------------------- */

add("table-basic", "| a | b |\n|---|---|\n| 1 | 2 |");
add("table-aligned", "| left | center | right |\n|:-----|:------:|------:|\n| 1 | 2 | 3 |");
add("table-no-outer-pipes", "a | b\n--|--\n1 | 2");
add("table-with-marks", "| **b** | `c` |\n|---|---|\n| [l](/u) | *e* |");
add("table-escaped-pipe", "| a \\| b | c |\n|---|---|\n| 1 | 2 |");
add("table-header-only", "| a | b |\n|---|---|");
add("table-between-paras", "Before\n\n| a |\n|---|\n| 1 |\n\nAfter");
add("table-not-a-table", "| just | pipes |");

/* --- HTML ----------------------------------------------------------------- */

add("html-div", "<div>content</div>");
add("html-div-multiline", "<div>\ncontent\n</div>");
add("html-div-blank-line-inside", "<div>\n\n**markdown** inside\n\n</div>");
add("html-div-attrs", '<div class="note" id="x" data-a=\'1\'>content</div>');
add("html-div-nested", "<div><div>inner</div></div>");
add("html-unclosed-div", "<div><h1>hey</div>");
add("html-unclosed-open", "<div>\nopen only");
add("html-close-only", "</div>");
add("html-self-closing-block", "<hr />");
add("html-hr", "<hr>");
add("html-br-block", "<br>");
add("html-details", "<details>\n<summary>More</summary>\n\nHidden **content**.\n</details>");
add("html-details-one-line", "<details><summary>More</summary>Hidden</details>");
add("html-comment", "<!-- comment -->");
add("html-comment-multiline", "<!--\nmulti\nline\n-->");
add("html-comment-inline", "Text <!-- note --> more");
add("html-comment-between-paras", "a\n\n<!-- c -->\n\nb");
add("html-comment-unclosed", "<!-- never closed\n\nstill");
add("html-pre", "<pre>\n  preformatted\n    text\n</pre>");
add("html-script", "<script>\nconst a = 1 < 2;\n</script>");
add("html-style", "<style>\n.a { color: red; }\n</style>");
add(
  "html-iframe",
  '<iframe src="https://example.com/embed" width="560" height="315" allowfullscreen></iframe>',
);
add(
  "html-figure",
  '<figure>\n  <img src="/a.png" alt="A">\n  <figcaption>Caption</figcaption>\n</figure>',
);
add("html-table", "<table>\n<tr><td>a</td></tr>\n</table>");
add("html-p", "<p>paragraph</p>");
add("html-span-inline", 'Text <span class="x">span</span> text');
add("html-kbd", "Press <kbd>Ctrl</kbd>+<kbd>C</kbd>");
add("html-abbr", '<abbr title="HyperText">HTML</abbr> is fun');
add("html-inline-unclosed", "Text <span>never closed");
add("html-inline-close-only", "Text </span> text");
add("html-inline-at-start", "<em>html em</em> then text");
add("html-inline-with-markdown", "<span>**not bold?**</span>");
add("html-custom-element", "<custom-element>content</custom-element>");
add("html-namespace-element", "<namespace:element>content</namespace:element>");
add("html-private-element", "<_private.element>content</_private.element>");
add("html-custom-self-closing", '<custom-element data-value="1" />');
add("html-uppercase-custom", "<CUSTOM-ELEMENT>content</CUSTOM-ELEMENT>");
add("html-custom-inline", "Before <namespace:element>inside</namespace:element> after");
add(
  "html-custom-nested",
  "<namespace:element><namespace:element>inside</namespace:element></namespace:element>",
);
add("html-aside-para-section", "<aside>First</aside>\n\nMiddle\n\n<section>Last</section>");
add("html-marquee", "<marquee>old</marquee>");
add("html-cdata", "<![CDATA[ data ]]>");
add("html-processing-instruction", "<?php echo 1; ?>");
add("html-declaration", "<!DOCTYPE html>");
add("html-block-then-para-no-blank", "<div>x</div>\nparagraph");
add("html-para-then-block-no-blank", "paragraph\n<div>x</div>");
add("html-lt-not-tag", "a < b > c");
add("html-lt-number", "1 <2 and 3> 2");
add("html-attribute-gt", '<span title="a > b">x</span>');
add("html-void-input", '<input type="checkbox" checked>');
add("html-svg", '<svg width="10" height="10"><circle cx="5" cy="5" r="4" /></svg>');
add("html-in-list-item", "- <div>block in list</div>");
add("html-in-quote", "> <div>quoted html</div>");
add("html-indented", "  <div>indented</div>");

/* --- Entities ------------------------------------------------------------- */

add("entity-amp", "Tom &amp; Jerry");
add("entity-copy", "&copy; 2026");
add("entity-decimal", "&#123; braces &#125;");
add("entity-hex", "&#x1F600; smile");
add("entity-nbsp", "a&nbsp;b");
add("entity-lt-gt", "&lt;div&gt;");
add("entity-quot", "&quot;quoted&quot;");
add("entity-invalid", "&notanentity; and &#xZZ;");
add("entity-bare-amp", "AT&T and a & b");
add("entity-in-code", "`&amp;`");
add("entity-in-link", "[a &amp; b](/u?x=1&amp;y=2)");
add("entity-mixed", "&mdash; &hellip; &rarr; &frac12;");

/* --- Escapes and special characters -------------------------------------- */

const punctuation = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";
const punctName: Record<string, string> = {
  "!": "bang",
  '"': "dquote",
  "#": "hash",
  $: "dollar",
  "%": "percent",
  "&": "amp",
  "'": "squote",
  "(": "lparen",
  ")": "rparen",
  "*": "star",
  "+": "plus",
  ",": "comma",
  "-": "dash",
  ".": "dot",
  "/": "slash",
  ":": "colon",
  ";": "semicolon",
  "<": "lt",
  "=": "equals",
  ">": "gt",
  "?": "question",
  "@": "at",
  "[": "lbracket",
  "\\": "backslash",
  "]": "rbracket",
  "^": "caret",
  _: "underscore",
  "`": "backtick",
  "{": "lbrace",
  "|": "pipe",
  "}": "rbrace",
  "~": "tilde",
};
for (const ch of punctuation) {
  const n = punctName[ch];
  add(`escape-${n}`, `a \\${ch} b`);
  add(`raw-mid-${n}`, `a ${ch} b`);
  add(`raw-start-${n}`, `${ch} start`);
  add(`raw-end-${n}`, `end ${ch}`);
  add(`raw-intraword-${n}`, `a${ch}b`);
}
add(
  "escape-all-punctuation",
  punctuation
    .split("")
    .map((ch) => `\\${ch}`)
    .join(""),
);
add("escape-backslash-non-punct", "\\a \\1 \\ ");
add("escape-double-backslash", "a \\\\ b");
add("escape-star-pair", "\\*not em\\*");
add("escape-underscore-pair", "\\_not em\\_");
add("escape-backtick-pair", "\\`not code\\`");
add("escape-tilde-pair", "\\~\\~not strike\\~\\~");
add("special-star-pair", "2 * 3 * 4");
add("special-underscore-words", "__init__ and _private");
add("special-brackets", "[not a link] and [x]");
add("special-brackets-paren", "[text] (not link)");
add("special-backtick-single", "a ` b");
add("special-tilde-pair", "~a~ and ~~b");
add("special-lt", "a <b");
add("special-amp-entity-like", "&copy is not &copy;");
add("special-hash-line-start", "#hashtag");
add("special-hash-space-escaped", "\\# Heading-like");
add("special-ordered-escaped", "1\\. Not a list");
add("special-ordered-paren-escaped", "1\\) Not a list");
add("special-year-dot", "2026. A year.");
add("special-dash-escaped", "\\- not a list");
add("special-plus-escaped", "\\+ not a list");
add("special-gt-escaped", "\\> not a quote");
add("special-equals-line", "text\n\\===");
add("special-pipe-text", "a | b | c");
add("special-dollar-math", "$x^2$ and $$y$$");
add("special-braces", "{curly} and {{double}}");
add("special-percent", "100% sure");
add("special-colon-emoji-code", ":smile: :+1:");
add("special-at-mention", "@someone");
add("special-url-like-text", "example.com/path");
add("special-emphasis-chars-in-word", "file_name_v2.txt and a*b*c");
add("special-trailing-backslash", "path\\");
add("special-quote-chars", "\"double\" 'single' “curly” ‘curly’");
add("special-ellipsis-dashes", "wait... -- and --- dashes");

/* --- Unicode -------------------------------------------------------------- */

add("unicode-emoji", "Hello 👋🏽 world 🎉");
add("unicode-emoji-zwj", "Family 👨‍👩‍👧‍👦 and flag 🏳️‍🌈");
add("unicode-cjk", "日本語のテキスト、中文、한국어");
add("unicode-rtl", "שלום עולם and مرحبا");
add("unicode-combining", "e\u0301 and n\u0303 and a\u030a");
add("unicode-nbsp", "a\u00a0b\u00a0\u00a0c");
add("unicode-nbsp-leading", "\u00a0leading nbsp");
add("unicode-nbsp-trailing", "trailing nbsp\u00a0");
add("unicode-zero-width", "zero\u200bwidth\u200cjoin\u200dthing\ufeff");
add("unicode-bom-start", "\ufeffBOM at start");
add("unicode-em-in-cjk", "日本*語*テ**キ**スト");
add("unicode-heading", "# Ünïcödé 🎉");
add("unicode-list", "- 🍎 apple\n- 🍌 banana");
add("unicode-link", "[café ☕](/café)");
add("unicode-image", "![日本](/画像.png)");
add("unicode-line-separator", "a\u2028b\u2029c");
add("unicode-ideographic-space", "a\u3000b");
add("unicode-astral-math", "𝔘𝔫𝔦𝔠𝔬𝔡𝔢 𝟙𝟚𝟛");

/* --- Mixed documents ------------------------------------------------------ */

add("doc-blog-post", [
  "# A post title",
  "",
  "An opening paragraph with a [link](https://example.com) and *emphasis*.",
  "",
  "## Section",
  "",
  "- first point",
  "- second point with `code`",
  "",
  "> A quote worth sharing.",
  "",
  "```ts",
  "const x: number = 1;",
  "```",
  "",
  "![A picture](/images/pic.jpg)",
  "",
  "Closing thoughts.",
  "",
]);
add("doc-trailing-image", "Intro paragraph.\n\n![End](/end.png)\n");
add("doc-trailing-list", "Intro.\n\n- a\n- b\n");
add("doc-trailing-code", "Intro.\n\n```\nx\n```\n");
add("doc-trailing-quote", "Intro.\n\n> q\n");
add("doc-trailing-hr", "Intro.\n\n---\n");
add("doc-trailing-html", "Intro.\n\n<div>x</div>\n");
add("doc-trailing-empty-paragraphs", "Intro.\n\n\n\n\n\n");
add("doc-curly-quotes-prose", "It’s a “test” — with an en–dash and… ellipsis.");
add("doc-link-list", [
  "- a fully-featured [sequencer](https://example.com/seq?ref=me), with options",
  "- a [theremin](https://example.com/theremin?ref=me) that uses your webcam",
]);
add("doc-footnote-syntax", "Text with a footnote[^1].\n\n[^1]: The footnote.");
add("doc-definition-list-syntax", "Term\n: Definition");
add("doc-front-matter-like", "---\ntitle: not frontmatter here\n---\n\nBody");
add("doc-heading-ids", "## Heading {#custom-id}");
add("doc-math-block", "$$\na^2 + b^2 = c^2\n$$");

/* --- MDX: imports and exports ------------------------------------------- */

add("mdx-import-single", "import Card from '../components/Card.astro';\n\n<Card />");
add("mdx-import-double-quotes", 'import Card from "../components/Card.astro";\n\n<Card />');
add("mdx-import-no-semicolon", "import Card from '../components/Card.astro'\n\n<Card />");
add("mdx-import-unused", "import Card from '../components/Card.astro';\n\nJust text.");
add("mdx-import-used-inline", "import Badge from './Badge.astro';\n\nText <Badge /> text.");
add("mdx-import-side-effect", "import '../styles/extra.css';\n\nText.");
add("mdx-import-named", "import { A, B as C } from './lib.ts';\n\n<A />");
add(
  "mdx-import-default-and-named",
  "import Metric, { ONE_YEAR } from './Metric.astro';\n\n<Metric since={ONE_YEAR} />",
);
add("mdx-import-multiline", [
  "import Metric, {",
  "  ONE_YEAR,",
  "  ONE_MONTH,",
  "} from '../../components/Metric.astro';",
  "import Stat from '../../components/Stat.astro';",
  "",
  'Helped <Metric id="x" since={ONE_YEAR} /> people.',
  "",
  "<Stat />",
]);
add("mdx-imports-many", [
  "import A from './A.astro';",
  "import B from './B.astro';",
  "import C from './C.astro';",
  "",
  "<A />",
  "",
  "<C />",
]);
add(
  "mdx-imports-blank-lines-between",
  "import A from './A.astro';\n\n\nimport B from './B.astro';\n\n<A />\n\n<B />",
);
add("mdx-imports-leading-blank", "\n\nimport A from './A.astro';\n\n<A />");
add("mdx-imports-no-blank-after", "import A from './A.astro';\n<A />");
add("mdx-imports-then-text-no-blank", "import A from './A.astro';\nText right after.");
add("mdx-import-not-leading", "Text first.\n\nimport Late from './Late.astro';\n\n<Late />");
add("mdx-import-namespace", "import * as Icons from './icons';\n\n<Icons.Star />");
add("mdx-import-only", "import A from './A.astro';");
add("mdx-import-only-trailing-newline", "import A from './A.astro';\n");
add("mdx-import-dotted-usage", "import UI from './ui';\n\n<UI.Button>Go</UI.Button>");
add("mdx-import-crlf", "import A from './A.astro';\r\n\r\n<A />\r\n");
add("mdx-export-const", "export const meta = { title: 'Hi' };\n\nText.");
add("mdx-export-multiline", "export const items = [\n  { a: 1 },\n  { a: 2 },\n];\n\nText.");
add("mdx-export-function", "export function double(x) {\n  return x * 2;\n}\n\nText.");
add("mdx-export-after-import", "import A from './A.astro';\nexport const n = 1;\n\n<A n={n} />");
add(
  "mdx-export-default",
  "export default function Layout({ children }) {\n  return children;\n}\n\nBody.",
);
add("mdx-export-mid-document", "Intro.\n\nexport const late = 1;\n\nOutro.");

/* --- MDX: expressions ----------------------------------------------------- */

add("mdx-expression-block", "{1 + 1}");
add("mdx-expression-block-multiline", "{\n  items.map((i) => i.name)\n}");
add("mdx-expression-comment", "{/* a comment */}");
add("mdx-expression-inline", "Value: {count} items.");
add("mdx-expression-jsx-map", "{items.map((item) => <Card {...item} />)}");
add("mdx-expression-unbalanced", "{ not closed");
add("mdx-expression-in-heading", "# Total {total}");
add("mdx-braces-escaped", "\\{not an expression\\}");

/* --- MDX: components ------------------------------------------------------ */

add("mdx-component-self-closing", '<Gallery tone="warm" />');
add("mdx-component-self-closing-no-space", "<Gallery/>");
add("mdx-component-no-props", "<Divider />");
add("mdx-component-children-text", "<Callout>Plain text inside.</Callout>");
add("mdx-component-children-multiline", "<Callout>\nParagraph inside.\n</Callout>");
add("mdx-component-children-indented", '<Caption media="a/b">\n  The caption text\n</Caption>');
add(
  "mdx-component-children-indented-wrapped",
  '<Caption media="a/b">\n  A caption – [take a\n  listen!](https://example.com/x?t=abc)\n</Caption>',
);
add(
  "mdx-component-children-markdown",
  "<Callout>\n\n**Bold** and *em* with [link](/u).\n\n</Callout>",
);
add("mdx-component-children-list", "<Callout>\n- one\n- two\n</Callout>");
add("mdx-component-children-heading", "<Section>\n## Inside heading\n\nText.\n</Section>");
add("mdx-component-children-code", "<Section>\n```js\nconst x = 1;\n```\n</Section>");
add("mdx-component-children-image", "<Section>\n![alt](/a.png)\n</Section>");
add("mdx-component-children-quote", "<Section>\n> quoted\n</Section>");
add("mdx-component-children-blank-lines", "<Section>\n\n\nText.\n\n\n</Section>");
add("mdx-component-empty-children", "<Section></Section>");
add("mdx-component-empty-children-newline", "<Section>\n</Section>");
add("mdx-component-close-tag-with-text", '<Video id="abc"></Video>');
add("mdx-component-props-string-double", '<Card title="Hello" />');
add("mdx-component-props-string-single", "<Card title='Hello' />");
add("mdx-component-props-string-escaped", '<Card title="Say &quot;hi&quot;" />');
add("mdx-component-props-string-with-gt", '<Card title="a > b" />');
add("mdx-component-props-number", "<Badge rating={5}>React</Badge>");
add("mdx-component-props-boolean-bare", "<Card featured />");
add("mdx-component-props-boolean-expr", "<Card featured={false} />");
add(
  "mdx-component-props-array",
  '<Item roles={[{"title":"A","years":"2020"},{"title":"B","years":"2021"}]} />',
);
add("mdx-component-props-object", "<Card style={{ color: 'red', gap: 2 }} />");
add("mdx-component-props-template", "<Card title={`Hi ${name}`} />");
add("mdx-component-props-spread", "<Card {...props} />");
add("mdx-component-props-arrow", "<Button onClick={() => alert('x > y')} />");
add("mdx-component-props-jsx", "<Card icon={<Star size={2} />} />");
add("mdx-component-props-unparseable", "<Card title={unclosed />");
add("mdx-component-props-multiline", [
  "<Item",
  '  icon="star"',
  '  name="Example"',
  "  roles={[",
  "    { title: 'Engineer', years: '2020 - 2022' },",
  "  ]}",
  "/>",
]);
add("mdx-component-props-multiline-children", [
  "<Intro",
  "  media={[",
  "    { media: 'a/b', caption: \"It's '26\" },",
  "    { media: 'c', caption: \"Park\" },",
  "  ]}",
  ">",
  "  **Someone** is a [person](/about) who likes",
  "  building [things](/projects).",
  "</Intro>",
]);
add("mdx-component-props-class", '<Section class="wide">\nText\n</Section>');
add("mdx-component-props-hyphenated", '<Card data-id="1" aria-label="x" />');
add("mdx-component-nested", '<Grid>\n<Card name="A" />\n<Card name="B" />\n</Grid>');
add(
  "mdx-component-nested-indented",
  '<Grid>\n  <Card name="A">\n    Text A\n  </Card>\n  <Card name="B" />\n</Grid>',
);
add("mdx-component-nested-blank-lines", [
  "<Experience>",
  '<Item name="First">',
  "First role.",
  "</Item>",
  "",
  '<Item name="Second">',
  "Second role.",
  "</Item>",
  "</Experience>",
  "",
  "<Stat />",
]);
add("mdx-component-nested-same-name", "<Box>\n<Box>inner</Box>\n</Box>");
add("mdx-component-nested-badges", [
  "<Skills>",
  "  <Badge rating={5}>TypeScript</Badge>",
  "  <Badge rating={4}>Python</Badge>",
  "  <Badge rating={1}>Rust</Badge>",
  "</Skills>",
]);
add("mdx-component-list-of-items", [
  "<IconList>",
  '<IconItem icon="briefcase">',
  "Working at [Company](https://example.com/)",
  "</IconItem>",
  "",
  '<IconItem icon="sprout">',
  "  Building [Thing](/projects#thing), an open source app",
  "</IconItem>",
  "</IconList>",
]);
add("mdx-component-inline", 'Before <Badge tone="soft" /> middle <Chip size="sm" /> after');
add("mdx-component-inline-children", "Text <Em>inline child</Em> text.");
add("mdx-component-inline-start", "<Badge /> at the start");
add("mdx-component-inline-in-list", "- item <Badge />");
add("mdx-component-inline-in-heading", "## Heading <Badge />");
add(
  "mdx-component-inline-long-paragraph",
  'I work on [A](/a), a tool that helped <Metric id="x" metric="visitors" since={ONE_YEAR} /> people. Also [B](https://b.example).',
);
add("mdx-component-between-paragraphs", "Before.\n\n<Card />\n\nAfter.");
add("mdx-component-no-blank-around", "Before.\n<Card />\nAfter.");
add("mdx-component-consecutive", "<A />\n<B />");
add("mdx-component-consecutive-blank", "<A />\n\n<B />");
add("mdx-component-trailing", "Text.\n\n<Card />\n");
add("mdx-component-leading-indent", "  <Card />");
add("mdx-component-unclosed", "<Callout>\nNever closed.");
add("mdx-component-unclosed-self", '<Callout title="x"');
add("mdx-component-mismatched-close", "<Callout>\ntext\n</Other>");
add("mdx-component-close-only", "</Callout>");
add("mdx-component-in-list", "- <Card />\n- text");
add("mdx-component-in-quote", "> <Card />");
add("mdx-component-fragment", "<>\nFragment content\n</>");
add("mdx-component-dotted", "<UI.Button>Go</UI.Button>");
add("mdx-component-html-inside", '<Card>\n<div class="x">raw html</div>\n</Card>');
add("mdx-component-html-inline-inside", "<Card>\nText with <kbd>K</kbd> inside.\n</Card>");
add("mdx-component-expression-child", "<Card>\n{value}\n</Card>");
add("mdx-component-comment-child", "<Card>\n{/* note */}\nText\n</Card>");
add("mdx-component-text-and-component-child", "<Card>\nText first.\n\n<Inner />\n</Card>");

/* --- MDX: slots ----------------------------------------------------------- */

add(
  "mdx-slot-fragment",
  '<Card>\n<Fragment slot="header">Header text</Fragment>\nBody text.\n</Card>',
);
add(
  "mdx-slot-fragment-multiline",
  '<Card>\n<Fragment slot="header">\n## Title\n\nIntro **bold**.\n</Fragment>\n\nBody.\n</Card>',
);
add("mdx-slot-fragment-only", '<Card>\n<Fragment slot="footer">\nFooter.\n</Fragment>\n</Card>');
add(
  "mdx-slot-fragment-two",
  '<Card>\n<Fragment slot="a">A</Fragment>\n<Fragment slot="b">B</Fragment>\n</Card>',
);
add(
  "mdx-slot-fragment-indented",
  '<Card>\n  <Fragment slot="header">\n    Indented header\n  </Fragment>\n  Indented body.\n</Card>',
);
add("mdx-slot-element", '<Card>\n<h2 slot="title">Element slot</h2>\nBody.\n</Card>');
add("mdx-slot-element-div", '<Card>\n<div slot="aside">\nAside text\n</div>\n</Card>');
add("mdx-slot-element-img", '<Card>\n<img slot="media" src="/a.png" alt="A" />\nCaption.\n</Card>');
add("mdx-slot-component", '<Card>\n<Icon slot="icon" name="star" />\nBody.\n</Card>');
add(
  "mdx-slot-raw-html",
  '<Card>\n<Fragment slot="extra">\n<div class="x">raw</div>\n</Fragment>\n</Card>',
);
add(
  "mdx-slot-mixed-markdown-html",
  '<Card>\n<Fragment slot="extra">\nText\n\n<aside>raw</aside>\n\nMore text\n</Fragment>\n</Card>',
);
add("mdx-slot-single-quotes", "<Card>\n<Fragment slot='header'>H</Fragment>\n</Card>");
add("mdx-slot-expression-name", "<Card>\n<Fragment slot={name}>H</Fragment>\n</Card>");
add("mdx-slot-empty-fragment", '<Card>\n<Fragment slot="header"></Fragment>\nBody.\n</Card>');
add(
  "mdx-slot-nested-component",
  '<Card>\n<Fragment slot="header">\n<Badge>New</Badge>\n</Fragment>\n</Card>',
);

/* --- MDX: lowercase HTML -------------------------------------------------- */

add("mdx-html-div", '<div class="note">\nText in div.\n</div>');
add("mdx-html-inline", "Text <span>span</span> and <kbd>K</kbd>.");
add("mdx-html-self-closing-br", "Line<br />break");
add("mdx-html-void-unclosed-br", "Line<br>break");
add("mdx-html-classname", '<div className="x">jsx attr</div>');
add("mdx-html-style-object", "<div style={{ color: 'red' }}>styled</div>");
add("mdx-html-comment", "<!-- html comment in mdx -->");
add("mdx-html-iframe", '<iframe src="https://example.com/embed" allowfullscreen></iframe>');
add("mdx-html-img", '<img src="/a.png" alt="A" />');
add("mdx-html-details", "<details>\n<summary>More</summary>\n\nHidden.\n</details>");
add("mdx-html-wrapping-component", "<div>\n<Card />\n</div>");

/* --- MDX: realistic documents -------------------------------------------- */

add("mdx-doc-projects-page", [
  "import Metrics from '../components/Metrics.astro';",
  "import Video from '../components/Video.astro';",
  "import Captioned from '../components/Captioned.astro';",
  "",
  "# Projects",
  "",
  "## First project",
  "",
  "A web app designed to be minimal and snappy.",
  "",
  '<Metrics siteId="00000000-0000-0000-0000-000000000000" />',
  "",
  "[Visit](https://example.com) • [Source](https://example.org/src)",
  "",
  '<Captioned media="projects/one_1">',
  "  The home feed in light mode",
  "</Captioned>",
  "",
  '<Video videoID="abc123"></Video>',
  "",
  "## Second project",
  "",
  "- a [sequencer](https://example.com/seq?ref=me), with options",
  "- a [piano](https://example.com/piano?ref=me) you can play",
  "",
]);
add("mdx-doc-home-page", [
  "import Intro from '../components/home/Intro.astro';",
  "import IconList from '../components/IconList.astro';",
  "import IconItem from '../components/IconItem.astro';",
  "import Arrows from '../components/Arrows.astro';",
  "",
  "<Arrows />",
  "",
  "<Intro",
  "  media={[",
  "    { media: 'polaroids/street', caption: \"Street '26\" },",
  "    { media: 'party', caption: \"Park '25\" },",
  "  ]}",
  ">",
  "  **Someone** is a [writer](/about) who likes",
  "  building [projects](/projects). They",
  "  [currently](/now) live somewhere.",
  "</Intro>",
  "",
  "## Now, at a glance",
  "",
  "<IconList>",
  '<IconItem icon="briefcase">',
  "Working at [Company](https://example.com/)",
  "</IconItem>",
  "",
  '<IconItem icon="mic">',
  "  Singing with a [choir](https://example.org/)",
  "</IconItem>",
  "</IconList>",
  "",
]);
add("mdx-doc-resume", [
  "import Metric, {",
  "  ONE_YEAR,",
  "} from '../../components/Metric.astro';",
  "import Stat from '../../components/Stat.astro';",
  "import Experience from '../../components/sections/Experience.astro';",
  "import Item from '../../components/Item.astro';",
  "",
  "<Experience>",
  '<Item icon="/a.png" name="Company" subtitle="Thing" roles={[',
  "  { title: 'Engineer', years: '2022 - now' },",
  "]}>",
  '- Built **things** that helped <Metric id="x" since={ONE_YEAR} /> people',
  "- Led a team",
  "</Item>",
  "</Experience>",
  "",
  "<Stat />",
  "",
  'I won the "Best Thing" track of a hackathon.',
]);
add("mdx-doc-recommendation", [
  "I only recently found out about this ",
  "  ",
  "and I loved it. It's *great*.",
]);

/* --- MDX: slot schemas (afterSchemas) ------------------------------------ */

const cardSchema = (slots: string[], hasDefaultSlot: boolean): Record<string, SlotSchema> => ({
  Card: { slots, hasDefaultSlot },
});

add("schema-default-slot-missing", "<Card />", { ...mdxOnly, schemas: cardSchema([], true) });
add("schema-default-slot-present", "<Card>\nBody.\n</Card>", {
  ...mdxOnly,
  schemas: cardSchema([], true),
});
add("schema-no-default-slot-empty", "<Card></Card>", {
  ...mdxOnly,
  schemas: cardSchema([], false),
});
add("schema-no-default-slot-content", "<Card>\nKept body.\n</Card>", {
  ...mdxOnly,
  schemas: cardSchema([], false),
});
add("schema-named-missing", "<Card />", {
  ...mdxOnly,
  schemas: cardSchema(["header", "footer"], false),
});
add("schema-named-and-default-missing", "<Card />", {
  ...mdxOnly,
  schemas: cardSchema(["header", "footer"], true),
});
add(
  "schema-named-partly-present",
  '<Card>\n<Fragment slot="footer">Foot</Fragment>\nBody.\n</Card>',
  { ...mdxOnly, schemas: cardSchema(["header", "footer"], true) },
);
add(
  "schema-undeclared-named-present",
  '<Card>\n<Fragment slot="old">Old content</Fragment>\n</Card>',
  { ...mdxOnly, schemas: cardSchema(["header"], false) },
);
add(
  "schema-empty-undeclared-fragment",
  '<Card>\n<Fragment slot="old"></Fragment>\nBody.\n</Card>',
  { ...mdxOnly, schemas: cardSchema(["header"], true) },
);
add(
  "schema-nested-components",
  '<Grid>\n<Card name="A" />\n<Card name="B">\nB body\n</Card>\n</Grid>',
  {
    ...mdxOnly,
    schemas: {
      Grid: { slots: [], hasDefaultSlot: true },
      Card: { slots: ["header"], hasDefaultSlot: true },
    },
  },
);
add("schema-unknown-component", "<Other />\n\n<Card />", {
  ...mdxOnly,
  schemas: cardSchema(["a"], true),
});
add(
  "schema-with-imports",
  "import Card from './Card.astro';\nimport Unused from './Unused.astro';\n\n<Card />\n\nText.",
  { ...mdxOnly, schemas: cardSchema(["header"], true) },
);
add("schema-inline-component", "Text <Card /> inline.", {
  ...mdxOnly,
  schemas: cardSchema(["header"], true),
});
add("schema-slot-order", '<Card>\n<Fragment slot="c">C</Fragment>\n</Card>', {
  ...mdxOnly,
  schemas: cardSchema(["a", "b", "c", "d"], true),
});

export const markdownCorpus: CorpusCase[] = cases;

export function corpusFor(mode: Mode): CorpusCase[] {
  return cases.filter((c) => !c.modes || c.modes.includes(mode));
}
