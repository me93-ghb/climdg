//! Graph model + resolution + build + export. Turns ParsedFiles into nodes/edges.

use crate::parse::ParsedFile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Component, Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Note,
    Tag,
    Ghost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    #[default]
    Link,
    Embed,
    Tag,
}

// The layout fields (`degree`, `x`, `y`) are computed by climdg, so a tool feeding a
// graph on stdin may omit them; `#[serde(default)]` fills them and `recompute_degrees`
// + `layout` overwrite them. An edge needs only `source`/`target`; `weight`/`kind` default.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub id: usize,
    pub kind: NodeKind,
    pub label: String,
    #[serde(default)]
    pub path: Option<String>, // relative path for notes; None for tag/ghost
    #[serde(default)]
    pub degree: usize,
    #[serde(default)]
    pub x: f64, // layout position (set by layout::layout); 0.0 until laid out
    #[serde(default)]
    pub y: f64,
    // no velocity field; the cooling-capped integrator doesn't need one.
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edge {
    pub source: usize,
    pub target: usize,
    #[serde(default = "unit_weight")]
    pub weight: f32,
    #[serde(default)]
    pub kind: EdgeKind,
}

fn unit_weight() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

pub struct BuildOpts {
    pub tags_as_nodes: bool,
    pub ghost: bool,
    pub embeds: bool,
}

/// Resolves a wikilink/markdown target to a vault-relative path, trying in order:
/// strip-ext exact path -> unique basename -> case-insensitive basename.
struct Resolver<'a> {
    rel_set: HashMap<&'a str, ()>,
    by_base: HashMap<String, Vec<&'a str>>, // basename(no ext) -> paths
    by_base_ci: HashMap<String, Vec<&'a str>>, // lowercased basename -> paths
}

impl<'a> Resolver<'a> {
    fn new(files: &'a [String]) -> Self {
        let mut rel_set = HashMap::new();
        let mut by_base: HashMap<String, Vec<&str>> = HashMap::new();
        let mut by_base_ci: HashMap<String, Vec<&str>> = HashMap::new();
        for f in files {
            rel_set.insert(f.as_str(), ());
            let base = basename_no_ext(f);
            by_base.entry(base.clone()).or_default().push(f.as_str());
            by_base_ci
                .entry(base.to_lowercase())
                .or_default()
                .push(f.as_str());
        }
        for v in by_base.values_mut() {
            v.sort();
        }
        for v in by_base_ci.values_mut() {
            v.sort();
        }
        Resolver {
            rel_set,
            by_base,
            by_base_ci,
        }
    }

    fn resolve(&self, target: &str) -> Option<String> {
        let t = clean_target(target);
        if t.is_empty() {
            return None;
        }
        // exact relative path (with or without the .md the author may have typed)
        if self.rel_set.contains_key(t.as_str()) {
            return Some(t.clone());
        }
        let with_md = format!("{}.md", strip_md_ext(&t));
        if self.rel_set.contains_key(with_md.as_str()) {
            return Some(with_md);
        }
        // basename (unique preferred, else first sorted, so it stays deterministic)
        let base = basename_no_ext(&t);
        if let Some(v) = self.by_base.get(&base) {
            return Some(v[0].to_string());
        }
        if let Some(v) = self.by_base_ci.get(&base.to_lowercase()) {
            return Some(v[0].to_string());
        }
        None
    }
}

pub fn build(files: &[String], parsed: &[ParsedFile], opts: &BuildOpts) -> Graph {
    let resolver = Resolver::new(files);

    let mut nodes: Vec<Node> = Vec::new();
    let mut id_of_path: HashMap<&str, usize> = HashMap::new();
    for f in files {
        let id = nodes.len();
        id_of_path.insert(f.as_str(), id);
        nodes.push(Node {
            id,
            kind: NodeKind::Note,
            label: basename_no_ext(f),
            path: Some(f.clone()),
            degree: 0,
            x: 0.0,
            y: 0.0,
        });
    }

    let mut ghost_of: HashMap<String, usize> = HashMap::new();
    let mut tag_of: HashMap<String, usize> = HashMap::new();
    // (source,target) -> (kind, weight); parallel links collapse to one weighted edge.
    let mut acc: HashMap<(usize, usize), (EdgeKind, f32)> = HashMap::new();

    let add_edge =
        |acc: &mut HashMap<(usize, usize), (EdgeKind, f32)>, s: usize, d: usize, k: EdgeKind| {
            if s == d {
                return; // drop self-links; flip this if a vault wants them shown.
            }
            let e = acc.entry((s, d)).or_insert((k, 0.0));
            e.1 += 1.0;
        };

    for (f, pf) in files.iter().zip(parsed) {
        let src = id_of_path[f.as_str()];

        for link in &pf.wikilinks {
            if link.embed && !opts.embeds {
                continue;
            }
            let kind = if link.embed {
                EdgeKind::Embed
            } else {
                EdgeKind::Link
            };
            match resolver.resolve(&link.target) {
                Some(dst_path) => {
                    let dst = id_of_path[dst_path.as_str()];
                    add_edge(&mut acc, src, dst, kind);
                }
                None if opts.ghost => {
                    let name = clean_target(&link.target);
                    let gid = *ghost_of.entry(name.clone()).or_insert_with(|| {
                        let id = nodes.len();
                        nodes.push(Node {
                            id,
                            kind: NodeKind::Ghost,
                            label: name.clone(),
                            path: None,
                            degree: 0,
                            x: 0.0,
                            y: 0.0,
                        });
                        id
                    });
                    add_edge(&mut acc, src, gid, EdgeKind::Link);
                }
                None => {}
            }
        }

        for url in &pf.mdlinks {
            if let Some(dst_path) = resolver.resolve(url) {
                let dst = id_of_path[dst_path.as_str()];
                add_edge(&mut acc, src, dst, EdgeKind::Link);
            } else if opts.ghost {
                let name = clean_target(url);
                let gid = *ghost_of.entry(name.clone()).or_insert_with(|| {
                    let id = nodes.len();
                    nodes.push(Node {
                        id,
                        kind: NodeKind::Ghost,
                        label: name.clone(),
                        path: None,
                        degree: 0,
                        x: 0.0,
                        y: 0.0,
                    });
                    id
                });
                add_edge(&mut acc, src, gid, EdgeKind::Link);
            }
        }

        if opts.tags_as_nodes {
            for tag in pf.fm_tags.iter().chain(pf.body_tags.iter()) {
                let tid = *tag_of.entry(tag.clone()).or_insert_with(|| {
                    let id = nodes.len();
                    nodes.push(Node {
                        id,
                        kind: NodeKind::Tag,
                        label: format!("#{tag}"),
                        path: None,
                        degree: 0,
                        x: 0.0,
                        y: 0.0,
                    });
                    id
                });
                add_edge(&mut acc, src, tid, EdgeKind::Tag);
            }
        }
    }

    // materialize edges, sorted for determinism, and tally degree (in+out).
    let mut edges: Vec<Edge> = acc
        .into_iter()
        .map(|((source, target), (kind, weight))| Edge {
            source,
            target,
            weight,
            kind,
        })
        .collect();
    edges.sort_by_key(|e| (e.source, e.target));
    for e in &edges {
        nodes[e.source].degree += 1;
        nodes[e.target].degree += 1;
    }

    Graph { nodes, edges }
}

impl Graph {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("graph is serializable")
    }

    /// Parse a prebuilt graph from JSON (the schema `to_json` emits). Lets another
    /// tool supply its own model instead of climdg walking a vault. The layout fields
    /// (`degree`/`x`/`y`) may be omitted; climdg recomputes and lays them out.
    pub fn from_json(s: &str) -> serde_json::Result<Graph> {
        serde_json::from_str(s)
    }

    /// Reject a fed graph that would break the invariants the layout, renderer, and
    /// exporter rely on: ids must be `0..n` in order, every edge must reference a
    /// node in range, and every path must stay inside the vault.
    /// This is a trust boundary: the JSON is external input.
    pub fn validate(&self) -> Result<(), String> {
        let n = self.nodes.len();
        for (i, node) in self.nodes.iter().enumerate() {
            if node.id != i {
                return Err(format!(
                    "node at position {i} has id {}; ids must be 0..n in order",
                    node.id
                ));
            }
            // The preview pane and $EDITOR open `vault.join(path)`, and `join` lets an
            // absolute path discard the root entirely while `..` walks out of it. Either
            // would let a fed graph read any file the user can, so refuse both here
            // rather than at each opener.
            if let Some(p) = &node.path {
                let is_escaping = Path::new(p).components().any(|c| {
                    matches!(
                        c,
                        Component::ParentDir | Component::RootDir | Component::Prefix(_)
                    )
                });
                if is_escaping {
                    return Err(format!(
                        "node {i} has path {p:?}; paths must stay inside the vault \
                         (no absolute paths, no `..`)"
                    ));
                }
            }
        }
        for (j, e) in self.edges.iter().enumerate() {
            if e.source >= n || e.target >= n {
                return Err(format!(
                    "edge {j} references a node id out of range (graph has {n} nodes)"
                ));
            }
        }
        Ok(())
    }

    /// Recompute every node's degree (in + out) from the edges, so a fed graph need
    /// not supply degrees and any it does supply stay consistent with the topology.
    /// Mirrors the tally in [`build`]. Call only after [`validate`] (indexes edges).
    pub fn recompute_degrees(&mut self) {
        for node in &mut self.nodes {
            node.degree = 0;
        }
        for e in &self.edges {
            self.nodes[e.source].degree += 1;
            self.nodes[e.target].degree += 1;
        }
    }

    pub fn to_dot(&self) -> String {
        // Positions are baked in, so render with `neato -n -Tsvg` (or fdp) to honor them.
        const SCALE: f64 = 400.0; // unit box -> points, so nodes don't overlap
        let mut s = String::from("// climdg layout; render: neato -n -Tsvg this.dot\ndigraph climdg {\n  node [shape=ellipse];\n");
        for n in &self.nodes {
            let shape = match n.kind {
                NodeKind::Note => "ellipse",
                NodeKind::Tag => "box",
                NodeKind::Ghost => "ellipse,style=dashed",
            };
            s.push_str(&format!(
                "  n{} [label=\"{}\", shape={}, pos=\"{:.1},{:.1}!\"];\n",
                n.id,
                dot_escape(&n.label),
                shape,
                n.x * SCALE,
                n.y * SCALE,
            ));
        }
        for e in &self.edges {
            s.push_str(&format!(
                "  n{} -> n{} [weight={}];\n",
                e.source, e.target, e.weight as u32
            ));
        }
        s.push_str("}\n");
        s
    }
}

fn dot_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Strip alias (`|`), heading (`#`), and surrounding whitespace from a link target.
fn clean_target(target: &str) -> String {
    target
        .split('|')
        .next()
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("")
        .trim()
        .replace('\\', "/")
}

fn strip_md_ext(s: &str) -> &str {
    for ext in [".md", ".markdown", ".MD", ".Markdown"] {
        if let Some(stripped) = s.strip_suffix(ext) {
            return stripped;
        }
    }
    s
}

/// basename of a path/target with any .md(x) extension removed.
fn basename_no_ext(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    strip_md_ext(base).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<String> {
        vec![
            "Ingredients/Salt.md".to_string(),
            "Recipes/Bolognese Ragù.md".to_string(),
            "Techniques/Making Stock.md".to_string(),
        ]
    }

    #[test]
    fn resolves_all_three_link_styles_to_one_node() {
        let f = files();
        let r = Resolver::new(&f);
        for t in [
            "Salt",
            "Ingredients/Salt",
            "Ingredients/Salt.md",
            "Salt#types",
        ] {
            assert_eq!(r.resolve(t).as_deref(), Some("Ingredients/Salt.md"), "{t}");
        }
    }

    #[test]
    fn alias_target_resolves() {
        let f = files();
        let r = Resolver::new(&f);
        assert_eq!(
            r.resolve("Making Stock|stock").as_deref(),
            Some("Techniques/Making Stock.md")
        );
    }

    #[test]
    fn unknown_target_is_dangling() {
        let f = files();
        let r = Resolver::new(&f);
        assert_eq!(r.resolve("Restaurants to Revisit"), None);
    }

    #[test]
    fn dangling_becomes_one_ghost_node_with_edges() {
        let files = vec!["A.md".to_string(), "B.md".to_string()];
        let parsed = vec![
            ParsedFile {
                wikilinks: vec![crate::parse::RawLink {
                    target: "Ghost".into(),
                    embed: false,
                }],
                ..Default::default()
            },
            ParsedFile {
                wikilinks: vec![crate::parse::RawLink {
                    target: "Ghost".into(),
                    embed: false,
                }],
                ..Default::default()
            },
        ];
        let g = build(
            &files,
            &parsed,
            &BuildOpts {
                tags_as_nodes: false,
                ghost: true,
                embeds: false,
            },
        );
        let ghosts: Vec<_> = g
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Ghost)
            .collect();
        assert_eq!(ghosts.len(), 1, "two links to same name => one ghost");
        assert_eq!(ghosts[0].degree, 2);
        assert_eq!(g.edges.len(), 2);
    }

    #[test]
    fn parallel_links_collapse_to_weight() {
        let files = vec!["A.md".to_string(), "B.md".to_string()];
        let parsed = vec![ParsedFile {
            wikilinks: vec![
                crate::parse::RawLink {
                    target: "B".into(),
                    embed: false,
                },
                crate::parse::RawLink {
                    target: "B".into(),
                    embed: false,
                },
            ],
            ..Default::default()
        }];
        let g = build(
            &files,
            &parsed,
            &BuildOpts {
                tags_as_nodes: false,
                ghost: true,
                embeds: false,
            },
        );
        assert_eq!(g.edges.len(), 1);
        assert_eq!(g.edges[0].weight, 2.0);
    }

    #[test]
    fn self_links_dropped() {
        let files = vec!["A.md".to_string()];
        let parsed = vec![ParsedFile {
            wikilinks: vec![crate::parse::RawLink {
                target: "A".into(),
                embed: false,
            }],
            ..Default::default()
        }];
        let g = build(
            &files,
            &parsed,
            &BuildOpts {
                tags_as_nodes: false,
                ghost: true,
                embeds: false,
            },
        );
        assert_eq!(g.edges.len(), 0);
    }

    #[test]
    fn json_roundtrips_through_from_json() {
        let files = vec!["A.md".to_string(), "B.md".to_string()];
        let parsed = vec![
            ParsedFile {
                wikilinks: vec![crate::parse::RawLink {
                    target: "B".into(),
                    embed: false,
                }],
                ..Default::default()
            },
            ParsedFile::default(),
        ];
        let g = build(
            &files,
            &parsed,
            &BuildOpts {
                tags_as_nodes: false,
                ghost: true,
                embeds: false,
            },
        );
        let round = Graph::from_json(&g.to_json()).expect("own export parses");
        round.validate().expect("own export is valid");
        assert_eq!(round.nodes.len(), g.nodes.len());
        assert_eq!(round.edges.len(), g.edges.len());
        assert_eq!(round.nodes[1].label, "B");
        assert_eq!(round.nodes[1].path.as_deref(), Some("B.md"));
        assert_eq!(round.edges[0].kind, EdgeKind::Link);
        assert_eq!(round.edges[0].weight, 1.0);
    }

    #[test]
    fn from_json_defaults_layout_fields_and_recomputes_degree() {
        // A producer supplies only topology: no x/y/degree, no edge weight/kind.
        let json = r#"{
            "nodes": [
                {"id": 0, "kind": "note", "label": "A"},
                {"id": 1, "kind": "note", "label": "B"}
            ],
            "edges": [{"source": 0, "target": 1}]
        }"#;
        let mut g = Graph::from_json(json).expect("minimal graph parses");
        g.validate().expect("valid");
        assert_eq!(g.nodes[0].x, 0.0);
        assert_eq!(g.edges[0].weight, 1.0); // defaulted
        assert_eq!(g.edges[0].kind, EdgeKind::Link); // defaulted
        g.recompute_degrees();
        assert_eq!(g.nodes[0].degree, 1);
        assert_eq!(g.nodes[1].degree, 1);
    }

    #[test]
    fn validate_rejects_out_of_range_edge() {
        let json =
            r#"{"nodes":[{"id":0,"kind":"note","label":"A"}],"edges":[{"source":0,"target":5}]}"#;
        let g = Graph::from_json(json).unwrap();
        assert!(
            g.validate().is_err(),
            "target 5 with 1 node must be rejected"
        );
    }

    #[test]
    fn validate_rejects_misordered_ids() {
        let json = r#"{"nodes":[{"id":3,"kind":"note","label":"A"}],"edges":[]}"#;
        let g = Graph::from_json(json).unwrap();
        assert!(g.validate().is_err(), "id 3 at position 0 must be rejected");
    }

    /// A fed graph names the files the preview pane and $EDITOR open. Left unchecked,
    /// it could point at anything the user can read.
    #[test]
    fn validate_rejects_paths_that_escape_the_vault() {
        for escape in [
            "/etc/passwd",
            "../outside/secret.txt",
            "notes/../../outside/secret.txt",
        ] {
            let json = format!(
                r#"{{"nodes":[{{"id":0,"kind":"note","label":"A","path":"{escape}"}}],"edges":[]}}"#
            );
            let g = Graph::from_json(&json).unwrap();
            assert!(
                g.validate().is_err(),
                "path {escape:?} escapes the vault and must be rejected"
            );
        }
    }

    #[test]
    fn validate_allows_ordinary_vault_relative_paths() {
        let json = r#"{"nodes":[{"id":0,"kind":"note","label":"A","path":"Ingredients/Salt.md"}],"edges":[]}"#;
        let g = Graph::from_json(json).unwrap();
        assert!(
            g.validate().is_ok(),
            "a normal relative path must be allowed"
        );
    }
}
