//! A page to try a stylesheet on.

/// An element, with where it is among others.
#[derive(Debug, Default)]
pub struct Node {
    pub tag: String,
    pub classes: Vec<String>,
    pub attributes: Vec<(String, String)>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// Its place among those beside it.
    pub place: usize,
    /// What to ask for it by.
    pub name: Option<String>,
}

/// Elements, each after the one it's in. The first is the root.
#[derive(Debug, Default)]
pub struct Dom {
    pub nodes: Vec<Node>,
}

impl Dom {
    /// Reads a page that has an element in every line, further in than the one
    /// it's in: `tag.class[attribute=value] = name`.
    pub fn read(text: &str) -> Self {
        let mut dom = Self::default();
        // Those the line is in, with how far in each is.
        let mut around: Vec<(usize, usize)> = Vec::new();
        for line in text.lines() {
            let element = line.trim_start();
            if element.is_empty() || element.starts_with('#') {
                continue;
            }
            let depth = line.len() - element.len();
            around.retain(|(other, _)| *other < depth);
            let (element, name) = match element.split_once(" = ") {
                Some((element, name)) => (element, Some(name.trim().to_string())),
                None => (element.trim_end(), None),
            };
            let (element, attributes) = element.split_once('[').unwrap_or((element, ""));
            let mut parts = element.split('.').map(str::to_string);
            let index = dom.nodes.len();
            let parent = around.last().map(|(_, parent)| *parent);
            let place = parent.map_or(0, |parent| dom.nodes[parent].children.len());
            let attributes = attributes.split('[').filter_map(|attribute| {
                let attribute = attribute.trim().strip_suffix(']')?;
                let (name, value) = attribute.split_once('=').unwrap_or((attribute, ""));
                Some((name.to_string(), value.to_string()))
            });
            dom.nodes.push(Node {
                tag: parts.next().unwrap_or_default(),
                classes: parts.collect(),
                attributes: attributes.collect(),
                parent,
                children: Vec::new(),
                place,
                name,
            });
            if let Some(parent) = parent {
                dom.nodes[parent].children.push(index);
            }
            around.push((depth, index));
        }
        dom
    }

    pub fn named(&self, name: &str) -> Option<usize> {
        let mut nodes = self.nodes.iter();
        nodes.position(|node| node.name.as_deref() == Some(name))
    }

    /// Those with the same parent, itself included.
    pub fn beside(&self, node: usize) -> &[usize] {
        match self.nodes[node].parent {
            Some(parent) => &self.nodes[parent].children,
            None => &[0],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_page() {
        let dom = Dom::read(
            "html\n  head\n  body.a.b = body\n    p[data-x=1 2][y]\n      em = em\n    p = last\n",
        );
        let body = dom.named("body").unwrap();
        assert_eq!(dom.nodes[body].classes, ["a", "b"]);
        assert_eq!(dom.nodes[body].place, 1);
        let last = dom.named("last").unwrap();
        assert_eq!(dom.nodes[last].parent, Some(body));
        assert_eq!(dom.beside(last).len(), 2);
        let em = dom.named("em").unwrap();
        let p = &dom.nodes[dom.nodes[em].parent.unwrap()];
        assert_eq!(p.attributes[0], ("data-x".into(), "1 2".into()));
        assert_eq!(p.attributes[1], ("y".into(), String::new()));
    }
}
