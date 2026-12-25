//! Do not pass an external SVG through GPUI's file-based image loader.
//! Resolve document fragments only, and bound reference expansion before usvg.
use anyhow::{Context, Result, bail, ensure};
use resvg::usvg;
use roxmltree::{Document, Node, NodeId, ParsingOptions};
use std::collections::{HashMap, HashSet};

struct Graph<'a, 'b> {
    ids: HashMap<&'a str, Node<'a, 'b>>,
    edges: HashMap<NodeId, Vec<String>>,
    path: HashSet<NodeId>,
    cost: usize,
    filters: usize,
}

impl<'a, 'b> Graph<'a, 'b> {
    fn visit(&mut self, node: Node<'a, 'b>) -> Result<()> {
        ensure!(
            self.path.len() < 64 && self.path.insert(node.id()),
            "Cyclic or deep SVG reference"
        );
        self.cost += 128 + node.attributes().map(|a| a.value().len()).sum::<usize>();
        ensure!(
            self.cost <= 8 * 1024 * 1024,
            "SVG expansion budget exceeded"
        );
        if node.tag_name().name() == "filter" {
            self.filters += node.children().filter(Node::is_element).count();
            ensure!(self.filters <= 64, "Too many SVG filter passes");
        }
        for child in node.children().filter(Node::is_element) {
            self.visit(child)?;
        }
        if let Some(list) = self.edges.get(&node.id()) {
            let targets = list
                .iter()
                .map(|k| {
                    self.ids
                        .get(k.as_str())
                        .copied()
                        .context("Missing local SVG reference")
                })
                .collect::<Result<Vec<_>>>()?;
            for target in targets {
                self.visit(target)?;
            }
        }
        self.path.remove(&node.id());
        Ok(())
    }
}

fn check_style(s: &str) -> Result<()> {
    ensure!(
        s.len() <= 16384
            && !s.contains(['@', '\\'])
            && !s.contains("/*")
            && !s.to_ascii_lowercase().contains("url")
            && s.matches('{').count() <= 128,
        "Unsupported SVG stylesheet"
    );
    Ok(())
}

pub(super) fn parse(bytes: &[u8]) -> Result<usvg::Tree> {
    let text = std::str::from_utf8(bytes)?;
    ensure!(
        !text.contains("<!DOCTYPE"),
        "SVG document types are disabled"
    );
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 32768,
            entity_resolver: None,
        },
    )?;
    let root = doc.root_element();
    ensure!(
        root.has_tag_name(("http://www.w3.org/2000/svg", "svg")),
        "Expected an SVG document"
    );
    let mut graph = Graph {
        ids: HashMap::new(),
        edges: HashMap::new(),
        path: HashSet::new(),
        cost: 0,
        filters: 0,
    };
    let mut commands = 0;
    for node in doc.descendants() {
        ensure!(!node.is_pi(), "SVG processing instructions are disabled");
        if !node.is_element() {
            continue;
        }
        let tag = node.tag_name().name();
        ensure!(
            node.tag_name().namespace() == Some("http://www.w3.org/2000/svg")
                && matches!(
                    tag,
                    "svg"
                        | "g"
                        | "title"
                        | "desc"
                        | "metadata"
                        | "style"
                        | "defs"
                        | "symbol"
                        | "use"
                        | "path"
                        | "circle"
                        | "ellipse"
                        | "rect"
                        | "polyline"
                        | "polygon"
                        | "line"
                        | "clipPath"
                        | "mask"
                        | "linearGradient"
                        | "radialGradient"
                        | "stop"
                        | "filter"
                        | "feGaussianBlur"
                        | "feOffset"
                        | "feBlend"
                        | "feColorMatrix"
                        | "feFlood"
                        | "feComposite"
                        | "feMerge"
                        | "feMergeNode"
                        | "feTurbulence"
                        | "feDropShadow"
                ),
            "Unsupported SVG element {tag}"
        );
        ensure!(
            node.ancestors().take(65).count() <= 64 && node.attributes().len() <= 96,
            "SVG complexity limit"
        );
        if tag == "style" {
            check_style(node.text().unwrap_or_default())?;
        }
        if let Some(id) = node.attribute("id") {
            ensure!(
                id.len() <= 256 && graph.ids.insert(id, node).is_none(),
                "Duplicate or invalid SVG id"
            );
        }
        for attr in node.attributes() {
            let name = attr.name().to_ascii_lowercase();
            let value = attr.value().trim();
            ensure!(
                !name.starts_with("on")
                    && !matches!(name.as_str(), "base" | "src")
                    && !value.contains('\\'),
                "Unsafe SVG attribute"
            );
            if name == "d" || name == "points" {
                commands += value
                    .bytes()
                    .filter(|b| b.is_ascii_alphabetic() || b.is_ascii_whitespace() || *b == b',')
                    .count();
                ensure!(commands <= 250_000, "SVG path budget exceeded");
                continue;
            }
            if name == "numoctaves" {
                ensure!(
                    value.parse::<u32>().is_ok_and(|n| n <= 6),
                    "SVG turbulence budget exceeded"
                );
            }
            if tag == "filter" && matches!(name.as_str(), "width" | "height" | "x" | "y") {
                let (v, max) = value
                    .strip_suffix('%')
                    .map_or((value, 8192.), |n| (n, 400.));
                ensure!(
                    v.parse::<f32>().is_ok_and(|n| n.abs() <= max),
                    "Oversized filter region"
                );
            }
            let links = graph.edges.entry(node.id()).or_default();
            if name == "href" {
                links.push(
                    value
                        .strip_prefix('#')
                        .context("External SVG reference")?
                        .to_owned(),
                );
            }
            if name == "style" {
                ensure!(
                    !value.contains('@') && !value.contains("/*"),
                    "Unsupported CSS"
                );
            }
            let lower = value.to_ascii_lowercase();
            if lower.contains("url") {
                ensure!(
                    lower.matches("url").count() == lower.matches("url(").count(),
                    "Invalid SVG URL"
                );
                for (offset, _) in lower.match_indices("url(") {
                    let (reference, _) = value[offset + 4..]
                        .split_once(')')
                        .context("Malformed SVG URL")?;
                    let id = reference
                        .trim()
                        .trim_matches(['\'', '"'])
                        .strip_prefix('#')
                        .context("Only local SVG fragments are allowed")?;
                    ensure!(id.len() <= 256, "Invalid SVG fragment");
                    links.push(id.to_owned());
                }
            }
            ensure!(links.len() <= 64, "Excessive SVG references");
        }
    }
    graph.visit(root)?;
    let opts = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &opts)?;
    let span = tree.size().width().max(tree.size().height());
    if !(0.01..=100_000.).contains(&span) || tree.root().children().is_empty() {
        bail!("Invalid or empty SVG canvas")
    }
    fn bounds(g: &usvg::Group, span: f32) -> Result<()> {
        let b = g.abs_layer_bounding_box();
        ensure!(
            b.width() <= span * 4. && b.height() <= span * 4.,
            "Oversized SVG layer"
        );
        for node in g.children() {
            if let usvg::Node::Group(child) = node {
                bounds(child, span)?;
            }
        }
        Ok(())
    }
    bounds(tree.root(), span)?;
    Ok(tree)
}
