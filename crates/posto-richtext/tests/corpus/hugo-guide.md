{{< lead >}}
Set up a **photo gallery** in a few minutes.
{{< /lead >}}

Before you begin, install the [extended edition](https://gohugo.io/installation/ "Installation") and read [the basics]({{< ref "guides/first_steps.md#set_up" >}}).

{{< figure
  src="images/my_photo_1.jpg"
  alt="A harbour [at dusk]"
  caption="Taken at > 1/60 s, *without* a tripod"
  class="w-full {rounded}"
>}}

## Shortcodes {#short_codes .wide}

Use {{< kbd "Ctrl" >}} + {{< kbd "C" >}} to stop the server, or {{% param "stop_command" %}} on Windows.
{{< br >}}
The version is {{< version >}}.

{{% notice tip "Did you know?" %}}
Content in here is *Markdown*, with `code` and a list:

* one
* two	(with a tab)

{{% /notice %}}

{{< highlight go "linenos=table,hl_lines=2 4-5" >}}
func main_loop(ctx *Context) []string {
	for i := range items { // <- not a_link [x](y)

		fmt.Println(`{{ .Title }}`)
	}
}
{{< /highlight >}}

1. Create the folder
   {{< tree "content/posts" >}}
2. Add a picture:

   ```yaml {file="config_dev.yaml"}
   params:
     gallery_size: 12
   ```
3. Run it

> [!WARNING]
> Files over 10_000 kB aren't resized.

![A harbour](<images/my photo 2.jpg> "The harbour")

{{</* figure src="not_run.jpg" */>}}

Inline maths such as $a_1 + b_1$ works, and so does a block:

$$
\sum_{i=0}^{n} x_i^2 = \frac{a_{n}}{b}
$$

Term
: What it means, on [another page][docs].

{{< gallery match="images/*" sortOrder="desc" rowHeight="150" margins="5" >}} {{< load-photoswipe >}}

[docs]: https://example.com/docs_2 'The docs'
