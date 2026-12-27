In Astro this is plain Markdown, so {{ this }} and {% that %} are only text.

# Setup #

__Install__ the CLI with `npm create astro@latest -- --template with_tailwind`, then open <https://localhost:4321/>.

~~~sh
cat <<'EOT' > .env
KEY_ONE={{ secret }}
EOT
~~~

![Our office](<../../assets/our office.jpg>)

* A list with stars
* and a [link with spaces](<./my notes.md> "Notes")
    * four spaces in
* https://astro.build and www.example.com/a_b

:::tip{icon="star_1"}
Directives are kept.
:::

- [ ] to do
- [x] done \[sic\]

1) one
1) two

Sub<sub>2</sub> and &copy; 2024&nbsp;Me &mdash; 5 \* 3, a\_b, C:\Users\me.

<details>
<summary>More</summary>

Hidden *text*.

</details>

<!-- prettier-ignore -->
| a|b |
|-|-|
|1|2 |

Read [the guide][g], [the guide][] or [g].

[g]: https://docs.astro.build/en/guides/markdown_content/
[the guide]: /guide
