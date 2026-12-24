//! Markup laid over markup, in a tree of this file's own.
use crate::{Out, pick, words};
use integra_math::random::Rng;
use integra_web::ui::html::escape;
use integra_web::ui::morph::{Kind, Tree, patch_children};

struct Item {
    kind: Kind,
    attributes: Vec<(String, String)>,
    data: String,
    children: Vec<usize>,
}

#[derive(Default)]
struct Page {
    nodes: Vec<Item>,
    changes: u64,
}

impl Page {
    fn add(&mut self, kind: Kind, attributes: Vec<(String, String)>, data: String) -> usize {
        self.nodes.push(Item { kind, attributes, data, children: Vec::new() });
        self.nodes.len() - 1
    }

    fn html(&self, n: usize) -> String {
        let node = &self.nodes[n];
        let inner = || node.children.iter().map(|&c| self.html(c)).collect::<String>();
        match &node.kind {
            Kind::Data(_) => escape(&node.data).into_owned(),
            Kind::Element(name) if name == "ROOT" => inner(),
            Kind::Element(name) => {
                let name = name.to_lowercase();
                let attributes: String = node.attributes.iter().map(|(n, v)| format!(" {n}=\"{}\"", escape(v))).collect();
                format!("<{name}{attributes}>{}</{name}>", inner())
            }
        }
    }
}

impl Tree for Page {
    type Node = usize;
    fn kind(&self, n: &usize) -> Kind {
        self.nodes[*n].kind.clone()
    }
    fn data(&self, n: &usize) -> String {
        self.nodes[*n].data.clone()
    }
    fn set_data(&mut self, n: &usize, data: &str) {
        self.nodes[*n].data = data.to_string();
        self.changes += 1;
    }
    fn children(&self, n: &usize) -> Vec<usize> {
        self.nodes[*n].children.clone()
    }
    fn attributes(&self, n: &usize) -> Vec<(String, String)> {
        self.nodes[*n].attributes.clone()
    }
    fn set_attribute(&mut self, n: &usize, name: &str, value: &str) {
        let attributes = &mut self.nodes[*n].attributes;
        match attributes.iter_mut().find(|(k, _)| k == name) {
            Some(a) => a.1 = value.to_string(),
            None => attributes.push((name.to_string(), value.to_string())),
        }
        self.changes += 1;
    }
    fn remove_attribute(&mut self, n: &usize, name: &str) {
        self.nodes[*n].attributes.retain(|(k, _)| k != name);
        self.changes += 1;
    }
    fn equal(&self, a: &usize, b: &usize) -> bool {
        self.html(*a) == self.html(*b)
    }
    fn insert(&mut self, parent: &usize, node: &usize, before: Option<&usize>) {
        for n in &mut self.nodes {
            n.children.retain(|c| c != node);
        }
        let children = &mut self.nodes[*parent].children;
        let at = before.and_then(|b| children.iter().position(|c| c == b)).unwrap_or(children.len());
        children.insert(at, *node);
        self.changes += 1;
    }
    fn remove(&mut self, parent: &usize, node: &usize) {
        self.nodes[*parent].children.retain(|c| c != node);
        self.changes += 1;
    }
}

/// Up to five things in `parent`, `depth` deep at most: words never beside words, which a page reads as one.
fn grow(p: &mut Page, r: &mut Rng, parent: usize, depth: u32) {
    let mut after_words = false;
    for _ in 0..r.below(6) {
        let kind = r.below(8);
        if kind < 2 {
            let says = format!("{}{}", pick(r, &["one", "two"]), words(r, 1));
            if !after_words {
                let n = p.add(Kind::Data(3), Vec::new(), says);
                p.nodes[parent].children.push(n);
            }
            after_words = true;
            continue;
        }
        after_words = false;
        let name = match kind {
            2 => "CANVAS",
            3 => "SECTION",
            4 => "SPAN",
            _ => "DIV",
        };
        let mut attributes = Vec::new();
        if r.below(3) == 0 {
            attributes.push(("class".to_string(), pick(r, &["a", "b"]).to_string()));
        }
        if r.below(3) == 0 {
            attributes.push(("title".to_string(), words(r, 2)));
        }
        match r.below(6) {
            0 | 1 => attributes.push(("data-key".to_string(), pick(r, &["k1", "k2", "k3", "k4"]).to_string())),
            2 => attributes.push(("id".to_string(), pick(r, &["k1", "k5"]).to_string())),
            _ => {}
        }
        let n = p.add(Kind::Element(name.to_string()), attributes, String::new());
        p.nodes[parent].children.push(n);
        if depth > 0 && kind != 2 {
            grow(p, r, n, depth - 1);
        }
    }
}

pub fn case(r: &mut Rng, out: &mut Out) {
    let mut p = Page::default();
    let [old, new] = [0, 1].map(|_| {
        let root = p.add(Kind::Element("ROOT".into()), Vec::new(), String::new());
        grow(&mut p, r, root, 2);
        root
    });
    out.say(p.html(old));
    out.say(p.html(new));
    patch_children(&mut p, &old, &new);
    out.say(p.html(old));
    out.say(p.changes);
}
