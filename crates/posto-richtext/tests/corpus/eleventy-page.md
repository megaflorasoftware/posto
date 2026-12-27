{% import "macros/ui.njk" as ui %}
{% set tabs = [ { id: "one_a", title: "One" }, { id: "two_b", title: "Two" } ] %}

{# A comment with *stars*, _lines_ and {{ braces }} #}

{{ ui.hero({ title: title, image: "/img/hero_large.jpg" }) | safe }}

Welcome, {{ user.first_name | default("some_one") }}! You have {{ count }} new
messages, which you can [read]({{ '/inbox/' | url }}) or [delete](/inbox/delete/?all=1&confirm=0).

{% callout "warn", "Heads_up" %}
This **isn't** done yet. See [[Release notes]] and [[roadmap|the plan]].
{% endcallout %}

{% for tab in tabs %}
### {{ tab.title }}

{{ tab.id }}
{% endfor %}

- {{ collections.posts | length }} posts
- {% if beta_mode %}beta{% else %}stable{% endif %} build
- <kbd>Ctrl</kbd>+<kbd>K</kbd>

{%- set codeBlock %}
```js
export default (config) => config.addFilter("my_filter", (x) => `${x}_y`);
```
{% endset -%}

:::note[Read *this*]
Containers come from a plugin.
:::

[TOC]

<div class="grid {{ gridClass }}">
  {% for img in images %}<img src="{{ img.src_url }}" alt="">{% endfor %}
</div>

| Name | Value |
|------|:-----:|
| `a_b` | {{ site.a_b }} |

***

Term with a trailing\
break and two spaces  
here.
