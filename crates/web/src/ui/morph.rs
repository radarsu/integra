//! Drawing markup again in place: the new markup is laid over the nodes already on the page, node
//! by node, rather than drawn anew (`innerHTML`). What is the same stays the node it was, so an
//! element keeps its hover, its focus, its scroll, its picture already decoded, and what plays on
//! it plays on: an entrance does not play again because a word changed. An element that changed
//! takes the new one's attributes, and a CSS transition on it plays (a choice lit, a tab's cursor
//! gliding). A canvas stays as it is, painted (what is painted on it is no markup's).
//!
//! **Which node is which.** An element with a key (`data-key`, else its `id`) is the old element
//! with that key, wherever it stood: a line inserted at the top of a list, or lines sorted, move
//! the elements they were and patch nothing else, as React's keys and morphdom's ids do. Without
//! a key, a node is the next old one of its kind that has no key either, in order; a node of
//! another kind in its place stays for a later one to take, and what nothing took is removed.
//!
//! The patching is [`patch_children`] (or [`patch_frame`], keeping only a frame and drawing what
//! it holds anew) over any [`Tree`]; the page's own (`Page`, in the browser) is the one a client
//! draws on, and the tests' a tree of their own. A panel draws through [`super::View`], which
//! patches every drawing after its first.

use std::collections::{HashMap, HashSet};

/// What a node is, as the patching compares them: an element and its name, or words (text, a
/// comment: its node type).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Element(String),
    Data(u16),
}

/// A tree of nodes the patching reads and changes.
pub trait Tree {
    type Node: Clone + PartialEq;
    fn kind(&self, node: &Self::Node) -> Kind;
    /// A node's words (text, a comment).
    fn data(&self, node: &Self::Node) -> String;
    fn set_data(&mut self, node: &Self::Node, data: &str);
    fn children(&self, node: &Self::Node) -> Vec<Self::Node>;
    fn attributes(&self, node: &Self::Node) -> Vec<(String, String)>;
    fn set_attribute(&mut self, node: &Self::Node, name: &str, value: &str);
    fn remove_attribute(&mut self, node: &Self::Node, name: &str);
    /// Whether two nodes are the same in every attribute and word, all the way down.
    fn equal(&self, a: &Self::Node, b: &Self::Node) -> bool;
    /// Put `node` (taken from the new markup, or one of `parent`'s own moved) in `parent` before
    /// `before` (none: last).
    fn insert(&mut self, parent: &Self::Node, node: &Self::Node, before: Option<&Self::Node>);
    fn remove(&mut self, parent: &Self::Node, node: &Self::Node);

    /// Which element a node is across drawings: its `data-key`, else its `id` (none: words, or
    /// an element with neither).
    fn key(&self, node: &Self::Node) -> Option<String> {
        let attributes = self.attributes(node);
        let named = |name: &str| attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        named("data-key").or_else(|| named("id"))
    }
}

/// Make `old`'s children those of `new`: each new one the old one it is (by key, else the next of
/// its kind) patched to it ([`patch`]) and moved where it goes, else taken in itself; old ones
/// nothing took are removed. `new`'s children are taken from it.
pub fn patch_children<T: Tree>(tree: &mut T, old: &T::Node, new: &T::Node) {
    children(tree, old, new, usize::MAX);
}

/// Make element `old` what `new` is, keeping only its frame: its own attributes and its first
/// `keep` children are patched ([`patch`]), the children after them replaced by `new`'s, drawn
/// anew (a menu's bar kept, the page under it turned).
pub fn patch_frame<T: Tree>(tree: &mut T, old: &T::Node, new: &T::Node, keep: usize) {
    patch_attributes(tree, old, new);
    children(tree, old, new, keep);
}

/// [`patch_children`], patching only the first `keep` of the new children; the rest are taken in
/// as they are.
fn children<T: Tree>(tree: &mut T, old: &T::Node, new: &T::Node, keep: usize) {
    let olds = tree.children(old);
    let news = tree.children(new);
    let keys: Vec<Option<String>> = olds.iter().map(|n| tree.key(n)).collect();
    let mut keyed: HashMap<&str, usize> = HashMap::new();
    for (at, key) in keys.iter().enumerate() {
        if let Some(key) = key {
            keyed.entry(key.as_str()).or_insert(at);
        }
    }
    let mut taken = vec![false; olds.len()];
    // A keyed child no new one names goes first, so nothing moves round what is going anyway.
    let wanted: HashSet<String> = news.iter().take(keep).filter_map(|n| tree.key(n)).collect();
    for (at, key) in keys.iter().enumerate() {
        if key.as_ref().is_some_and(|k| !wanted.contains(k)) {
            tree.remove(old, &olds[at]);
            taken[at] = true;
        }
    }
    // The first old child not taken yet: where the next new one goes, before it.
    let mut place = 0;
    for (i, fresh) in news.iter().enumerate() {
        while taken.get(place).is_some_and(|t| *t) {
            place += 1;
        }
        let before = olds.get(place);
        let kind = tree.kind(fresh);
        let was = match tree.key(fresh) {
            _ if i >= keep => None,
            Some(key) => keyed.get(key.as_str()).copied().filter(|&at| !taken[at] && tree.kind(&olds[at]) == kind),
            None => (place < olds.len() && keys[place].is_none() && tree.kind(&olds[place]) == kind).then_some(place),
        };
        match was {
            Some(at) => {
                taken[at] = true;
                if at != place {
                    tree.insert(old, &olds[at], before);
                }
                patch(tree, &olds[at], fresh);
            }
            None => tree.insert(old, fresh, before),
        }
    }
    for (was, taken) in olds.iter().zip(taken) {
        if !taken {
            tree.remove(old, was);
        }
    }
}

/// Make `old` what `new` (a node of its kind) is: its words, or its attributes and children. A
/// canvas keeps its own.
pub fn patch<T: Tree>(tree: &mut T, old: &T::Node, new: &T::Node) {
    if tree.equal(old, new) {
        return;
    }
    match tree.kind(old) {
        Kind::Data(_) => {
            let data = tree.data(new);
            if tree.data(old) != data {
                tree.set_data(old, &data);
            }
        }
        Kind::Element(name) if name.eq_ignore_ascii_case("canvas") => {}
        Kind::Element(_) => {
            patch_attributes(tree, old, new);
            patch_children(tree, old, new);
        }
    }
}

/// Give element `old` the attributes of `new`, setting only those that differ.
pub fn patch_attributes<T: Tree>(tree: &mut T, old: &T::Node, new: &T::Node) {
    let olds = tree.attributes(old);
    let news = tree.attributes(new);
    for (name, _) in &olds {
        if !news.iter().any(|(n, _)| n == name) {
            tree.remove_attribute(old, name);
        }
    }
    for (name, value) in &news {
        if !olds.iter().any(|(n, v)| n == name && v == value) {
            tree.set_attribute(old, name, value);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use page::{Page, focus, parse};

#[cfg(target_arch = "wasm32")]
mod page {
    use wasm_bindgen::JsCast;
    use web_sys::{Element, HtmlElement, HtmlInputElement, HtmlTemplateElement, Node};

    /// The SVG namespace: markup drawn into an element of it is SVG.
    const SVG: &str = "http://www.w3.org/2000/svg";

    use super::{Kind, Tree};

    /// The page's own nodes. An input's value and a box's tick follow their attributes: what a
    /// player typed is the attribute the dialog draws back, and an attribute changed under it is
    /// what the dialog decided (an amount cleared once it is given).
    pub struct Page;

    impl Tree for Page {
        type Node = Node;

        fn kind(&self, node: &Node) -> Kind {
            match node.node_type() {
                Node::ELEMENT_NODE => Kind::Element(node.node_name()),
                other => Kind::Data(other),
            }
        }

        fn data(&self, node: &Node) -> String {
            node.node_value().unwrap_or_default()
        }

        fn set_data(&mut self, node: &Node, data: &str) {
            node.set_node_value(Some(data));
        }

        fn children(&self, node: &Node) -> Vec<Node> {
            std::iter::successors(node.first_child(), Node::next_sibling).collect()
        }

        fn attributes(&self, node: &Node) -> Vec<(String, String)> {
            let Some(e) = node.dyn_ref::<Element>() else { return Vec::new() };
            e.get_attribute_names()
                .iter()
                .filter_map(|name| name.as_string())
                .filter_map(|name| e.get_attribute(&name).map(|value| (name, value)))
                .collect()
        }

        fn set_attribute(&mut self, node: &Node, name: &str, value: &str) {
            let Some(e) = node.dyn_ref::<Element>() else { return };
            let _ = e.set_attribute(name, value);
            follow(e, name, Some(value));
        }

        fn remove_attribute(&mut self, node: &Node, name: &str) {
            let Some(e) = node.dyn_ref::<Element>() else { return };
            let _ = e.remove_attribute(name);
            follow(e, name, None);
        }

        fn equal(&self, a: &Node, b: &Node) -> bool {
            a.is_equal_node(Some(b))
        }

        fn insert(&mut self, parent: &Node, node: &Node, before: Option<&Node>) {
            let _ = parent.insert_before(node, before);
        }

        fn remove(&mut self, parent: &Node, node: &Node) {
            let _ = parent.remove_child(node);
        }

        fn key(&self, node: &Node) -> Option<String> {
            let e = node.dyn_ref::<Element>()?;
            e.get_attribute("data-key").or_else(|| e.get_attribute("id"))
        }
    }

    /// An input's live value or tick, after its attribute `name` became `value`.
    fn follow(e: &Element, name: &str, value: Option<&str>) {
        let Some(input) = e.dyn_ref::<HtmlInputElement>() else { return };
        match name {
            "value" if input.value() != value.unwrap_or("") => input.set_value(value.unwrap_or("")),
            "checked" => input.set_checked(value.is_some()),
            _ => {}
        }
    }

    /// `html` parsed as `near`'s children would be (in its document; within an SVG element, as
    /// SVG: a layer of a chart drawn on its own), inert: nothing in it loads or plays until it is
    /// taken into the page. A node whose children are what `html` makes.
    pub fn parse(near: &Node, html: &str) -> Option<Node> {
        let template =
            near.owner_document()?.create_element("template").ok()?.dyn_into::<HtmlTemplateElement>().ok()?;
        let svg = near
            .dyn_ref::<Element>()
            .is_some_and(|e| e.namespace_uri().as_deref() == Some(SVG) && e.local_name() != "foreignObject");
        if svg {
            template.set_inner_html(&format!("<svg>{html}</svg>"));
            return template.content().first_child();
        }
        template.set_inner_html(html);
        Some(template.content().into())
    }

    /// Put keyboard focus on `root`'s element marked `data-focus="id"`, if there is one.
    pub fn focus(root: &Element, id: &str) {
        let Ok(Some(e)) = root.query_selector(&format!(r#"[data-focus="{id}"]"#)) else { return };
        if let Some(e) = e.dyn_ref::<HtmlElement>() {
            let _ = e.focus();
        } else if let Some(e) = e.dyn_ref::<web_sys::SvgElement>() {
            let _ = e.focus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node of the tests' tree: an element (its name and attributes) or words, and its children.
    struct Item {
        kind: Kind,
        attrs: Vec<(String, String)>,
        data: String,
        children: Vec<usize>,
    }

    /// A tree of the tests' own: its nodes in an arena.
    #[derive(Default)]
    struct Arena {
        nodes: Vec<Item>,
        /// What was done to the tree, to count.
        changes: usize,
    }

    enum Make {
        El(&'static str, Vec<(&'static str, &'static str)>, Vec<Make>),
        Text(&'static str),
    }

    fn el(name: &'static str, attrs: &[(&'static str, &'static str)], children: Vec<Make>) -> Make {
        Make::El(name, attrs.to_vec(), children)
    }

    fn text(words: &'static str) -> Make {
        Make::Text(words)
    }

    impl Arena {
        fn make(&mut self, m: Make) -> usize {
            let node = match m {
                Make::El(name, attrs, children) => Item {
                    kind: Kind::Element(name.to_string()),
                    attrs: attrs.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
                    data: String::new(),
                    children: children.into_iter().map(|c| self.make(c)).collect(),
                },
                Make::Text(words) => {
                    Item { kind: Kind::Data(3), attrs: Vec::new(), data: words.to_string(), children: Vec::new() }
                }
            };
            self.nodes.push(node);
            self.nodes.len() - 1
        }

        fn html(&self, n: usize) -> String {
            let node = &self.nodes[n];
            match &node.kind {
                Kind::Data(_) => node.data.clone(),
                Kind::Element(name) => {
                    let attrs: String = node.attrs.iter().map(|(n, v)| format!(r#" {n}="{v}""#)).collect();
                    let inner: String = node.children.iter().map(|&c| self.html(c)).collect();
                    format!("<{name}{attrs}>{inner}</{name}>")
                }
            }
        }
    }

    impl Tree for Arena {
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
            self.nodes[*n].attrs.clone()
        }
        fn set_attribute(&mut self, n: &usize, name: &str, value: &str) {
            let attrs = &mut self.nodes[*n].attrs;
            match attrs.iter_mut().find(|(k, _)| k == name) {
                Some(a) => a.1 = value.to_string(),
                None => attrs.push((name.to_string(), value.to_string())),
            }
            self.changes += 1;
        }
        fn remove_attribute(&mut self, n: &usize, name: &str) {
            self.nodes[*n].attrs.retain(|(k, _)| k != name);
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

    /// The tests' page: a bar of tabs over a body with a list.
    fn sheet(selected: usize, items: &[&'static str], title: &'static str) -> Make {
        let tab = |n: usize, name: &'static str| {
            el(
                "BUTTON",
                &[("role", "tab"), ("aria-selected", if n == selected { "true" } else { "false" })],
                vec![text(name)],
            )
        };
        el(
            "DIV",
            &[("class", "page")],
            vec![
                el("HEADER", &[], vec![tab(0, "Village"), tab(1, "Map")]),
                el("H1", &[], vec![text(title)]),
                el("UL", &[], items.iter().map(|i| el("LI", &[], vec![text(i)])).collect()),
            ],
        )
    }

    fn root(t: &mut Arena, m: Make) -> usize {
        let page = t.make(m);
        let root = t.make(el("ROOT", &[], vec![]));
        t.nodes[root].children.push(page);
        root
    }

    #[test]
    fn the_same_markup_changes_nothing() {
        let mut t = Arena::default();
        let old = root(&mut t, sheet(0, &["a", "b"], "Village"));
        let new = root(&mut t, sheet(0, &["a", "b"], "Village"));
        patch_children(&mut t, &old, &new);
        assert_eq!(t.changes, 0);
        assert_eq!(t.html(old), t.html(new));
    }

    #[test]
    fn what_changed_is_patched_in_place_and_the_rest_stays_the_node_it_was() {
        let mut t = Arena::default();
        let old = root(&mut t, sheet(0, &["a", "b", "c"], "Village"));
        let page = t.nodes[old].children[0];
        let bar = t.nodes[page].children[0];
        let tabs = t.nodes[bar].children.clone();
        let list = t.nodes[page].children[2];
        let first = t.nodes[list].children[0];
        let new = root(&mut t, sheet(1, &["a", "x"], "The realm"));
        let want = t.html(new);
        patch_children(&mut t, &old, &new);
        assert_eq!(t.html(old), want);
        // The tabs are the elements they were, their selection moved: what a transition plays on.
        assert_eq!(t.nodes[t.nodes[old].children[0]].children[0], bar);
        assert_eq!(t.nodes[bar].children, tabs);
        assert_eq!(
            t.nodes[tabs[1]].attrs,
            [("role".to_string(), "tab".to_string()), ("aria-selected".into(), "true".into())]
        );
        // The list's first line, the same, is untouched; the second's words changed, the third gone.
        assert_eq!(t.nodes[list].children.len(), 2);
        assert_eq!(t.nodes[list].children[0], first);
        // Two selections, a title's words, a line's words, a line removed.
        assert_eq!(t.changes, 5, "only what changed is touched");
    }

    #[test]
    fn a_node_of_another_kind_is_replaced_by_the_new_one() {
        let mut t = Arena::default();
        let old = root(&mut t, el("DIV", &[], vec![el("P", &[], vec![text("a")]), text("loose words")]));
        let new = root(&mut t, el("DIV", &[], vec![el("SECTION", &[("class", "s")], vec![]), el("P", &[], vec![])]));
        let fresh = t.nodes[t.nodes[new].children[0]].children[0];
        let want = t.html(new);
        patch_children(&mut t, &old, &new);
        assert_eq!(t.html(old), want);
        assert_eq!(t.nodes[t.nodes[old].children[0]].children[0], fresh, "the new section itself, taken in");
    }

    #[test]
    fn a_frame_keeps_its_first_parts_and_takes_the_rest_anew() {
        let mut t = Arena::default();
        let old = t.make(sheet(0, &["a", "b"], "Village"));
        let bar = t.nodes[old].children[0];
        let (title, list) = (t.nodes[old].children[1], t.nodes[old].children[2]);
        let new = t.make(sheet(1, &["a", "b"], "The realm"));
        let (fresh_title, fresh_list) = (t.nodes[new].children[1], t.nodes[new].children[2]);
        let want = t.html(new);
        patch_frame(&mut t, &old, &new, 1);
        assert_eq!(t.html(old), want);
        assert_eq!(t.nodes[old].children, [bar, fresh_title, fresh_list], "the bar kept, the page under it drawn anew");
        assert!(
            t.nodes.iter().all(|n| !n.children.contains(&title) && !n.children.contains(&list)),
            "the old page is gone"
        );
    }

    /// A list of lines, each keyed by its words.
    fn keyed_list(lines: &[&'static str]) -> Make {
        el("UL", &[], lines.iter().map(|&l| el("LI", &[("data-key", l)], vec![text(l)])).collect())
    }

    #[test]
    fn a_keyed_line_inserted_at_the_top_moves_nothing_and_patches_nothing_else() {
        let mut t = Arena::default();
        let old = root(&mut t, keyed_list(&["b", "c"]));
        let list = t.nodes[old].children[0];
        let (b, c) = (t.nodes[list].children[0], t.nodes[list].children[1]);
        let new = root(&mut t, keyed_list(&["a", "b", "c"]));
        let want = t.html(new);
        patch_children(&mut t, &old, &new);
        assert_eq!(t.html(old), want);
        assert_eq!(&t.nodes[list].children[1..], [b, c], "the lines that were are the elements they were");
        assert_eq!(t.changes, 1, "one line taken in, nothing else touched");
    }

    #[test]
    fn keyed_lines_sorted_are_the_elements_they_were_in_their_new_order() {
        let mut t = Arena::default();
        let old = root(&mut t, keyed_list(&["a", "b", "c"]));
        let list = t.nodes[old].children[0];
        let lines = t.nodes[list].children.clone();
        let new = root(&mut t, keyed_list(&["c", "a", "b"]));
        let want = t.html(new);
        patch_children(&mut t, &old, &new);
        assert_eq!(t.html(old), want);
        assert_eq!(t.nodes[list].children, [lines[2], lines[0], lines[1]]);
    }

    #[test]
    fn a_keyed_line_removed_takes_only_itself_away() {
        let mut t = Arena::default();
        let old = root(&mut t, keyed_list(&["a", "b", "c"]));
        let list = t.nodes[old].children[0];
        let lines = t.nodes[list].children.clone();
        let new = root(&mut t, keyed_list(&["a", "c"]));
        patch_children(&mut t, &old, &new);
        assert_eq!(t.nodes[list].children, [lines[0], lines[2]]);
        assert_eq!(t.changes, 1);
    }

    #[test]
    fn an_unkeyed_node_of_another_kind_in_the_way_waits_for_a_later_one_of_its_kind() {
        let mut t = Arena::default();
        let old = root(&mut t, el("DIV", &[], vec![el("P", &[("class", "kept")], vec![text("a")])]));
        let div = t.nodes[old].children[0];
        let p = t.nodes[div].children[0];
        let new = root(&mut t, el("DIV", &[], vec![el("H2", &[], vec![]), el("P", &[("class", "kept")], vec![text("a")])]));
        let want = t.html(new);
        patch_children(&mut t, &old, &new);
        assert_eq!(t.html(old), want);
        assert_eq!(t.nodes[div].children[1], p, "the paragraph is the one that was, a heading put before it");
    }

    #[test]
    fn a_canvas_keeps_what_is_painted_on_it() {
        let mut t = Arena::default();
        let old = root(&mut t, el("DIV", &[], vec![el("CANVAS", &[("width", "1200"), ("height", "1200")], vec![])]));
        let new = root(
            &mut t,
            el("DIV", &[("class", "on")], vec![el("CANVAS", &[("width", "256"), ("height", "256")], vec![])]),
        );
        patch_children(&mut t, &old, &new);
        assert_eq!(t.html(old), r#"<ROOT><DIV class="on"><CANVAS width="1200" height="1200"></CANVAS></DIV></ROOT>"#);
    }
}
