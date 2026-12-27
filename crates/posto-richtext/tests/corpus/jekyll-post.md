{% include toc.html min=2 max="3" %}

Jekyll {{ site.version }} was released on {{ page.date | date: "%B %-d, %Y" }}. Get it [from here]({{ site.baseurl }}{% link _docs/get_it.md %}) or read [the post]({% post_url 2024-02-01-a_new_era %}){:target="_blank" .btn_link}.
{: .notice--info}

{% if page.image.width > 600 and site.show_images %}
![{{ page.title }}]({{ "/assets/img/big picture_1.jpg" | relative_url }}){: width="600" }
*A caption with {{ page.author.name_full }}*
{% endif %}

{% highlight ruby linenos %}
def show_all(items)

  puts items.map { |i| "#{i}_x" } # => ["a_x", "b_x"] <b>
end
{% endhighlight %}

* TOC
{:toc}

Heading with an ID {#custom_id}
-------------------------------

{% assign posts = site.posts | where_exp: "p", "p.tags contains 'a_b'" %}
{% for post in posts limit:3 %}
* [{{ post.title }}]({{ post.url }}) -- {{ post.excerpt | strip_html | truncatewords: 20 }}
{% endfor %}

{% raw %}
Write `{{ page.title }}` or {% include x.html %} *as is*, [ok]?
{% endraw %}

{%- comment -%}
  TODO(some_one): remove <this> & [that]
{%- endcomment -%}

A footnote[^note_1] and a snake_case_name, 2 * 3 * 4 = 24, AT&T, x < y.

+ Loose items

+ stay loose

  {% include figure.html src="a_b.png" caption="*Hi*" %}

[^note_1]: With *emphasis*.
