//! Vault discovery + per-file scanning: frontmatter, wikilinks, markdown links, tags.
//! No graph building here; this layer just turns bytes into raw facts (see graph.rs).

use ignore::WalkBuilder;
use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// One markdown link target lifted verbatim from a file (unresolved).
#[derive(Debug, Clone)]
pub struct RawLink {
    pub target: String,
    pub embed: bool, // came from ![[..]]
}

/// Everything we extract from a single file before resolution.
#[derive(Debug, Default)]
pub struct ParsedFile {
    pub wikilinks: Vec<RawLink>,
    pub mdlinks: Vec<String>, // local-file link URLs only
    pub fm_tags: Vec<String>,
    pub body_tags: Vec<String>,
    pub aliases: Vec<String>,
}

fn wiki_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"!?\[\[([^\]]+)\]\]").unwrap())
}
fn mdlink_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[[^\]]*\]\(([^)]+)\)").unwrap())
}
fn fence_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // fenced ``` blocks only; indented code blocks not stripped. Add if a vault uses them.
    RE.get_or_init(|| Regex::new(r"(?s)```.*?```").unwrap())
}
fn linktarget_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\]\([^)]*\)").unwrap())
}
fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"#([A-Za-z][\w/-]*)").unwrap())
}
fn scheme_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z][a-z0-9+.-]*://").unwrap())
}

/// Walk `root`, honoring .gitignore, returning vault-relative `/`-separated paths
/// for files whose extension is in `exts`, minus anything under an `exclude` prefix.
/// Result is sorted for deterministic output.
pub fn discover(root: &Path, exts: &[String], exclude: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for dent in WalkBuilder::new(root).hidden(true).build().flatten() {
        if !dent.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let p = dent.path();
        let ext_ok = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e)))
            .unwrap_or(false);
        if !ext_ok {
            continue;
        }
        let rel = match p.strip_prefix(root) {
            Ok(r) => r.to_string_lossy().replace('\\', "/"),
            Err(_) => continue,
        };
        let excluded = exclude
            .iter()
            .any(|x| rel == *x || rel.starts_with(&format!("{}/", x.trim_end_matches('/'))));
        if excluded {
            continue;
        }
        out.push(rel);
    }
    out.sort();
    out
}

/// Read and scan one file. `rel` is the vault-relative path; `root` the vault root.
pub fn parse_file(root: &Path, rel: &str) -> std::io::Result<ParsedFile> {
    let raw = std::fs::read_to_string(root.join(rel))?;
    let mut pf = ParsedFile::default();

    let (fm, body) = split_frontmatter(&raw);
    if let Some(fm) = fm {
        pf.fm_tags = fm_list(fm, "tags");
        pf.aliases = fm_list(fm, "aliases");
    }

    let body = fence_re().replace_all(body, "");

    for cap in wiki_re().captures_iter(&body) {
        let whole = cap.get(0).unwrap().as_str();
        pf.wikilinks.push(RawLink {
            target: cap[1].to_string(),
            embed: whole.starts_with('!'),
        });
    }

    for cap in mdlink_re().captures_iter(&body) {
        let m = cap.get(0).unwrap();
        // skip image embeds: ![text](url)
        if m.start() > 0 && body.as_bytes()[m.start() - 1] == b'!' {
            continue;
        }
        let url = cap[1]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '<' || c == '>');
        if url.is_empty()
            || url.starts_with('#')
            || url.starts_with("mailto:")
            || url.starts_with("tel:")
            || scheme_re().is_match(url)
        {
            continue;
        }
        // local note links only: a .md(x) target or an explicit path
        if url.to_ascii_lowercase().ends_with(".md")
            || url.to_ascii_lowercase().ends_with(".markdown")
            || url.contains('/')
        {
            pf.mdlinks.push(url.to_string());
        }
    }

    // tags: strip link targets first so ](#anchor) urls aren't read as #tags.
    let tag_text = linktarget_re().replace_all(&body, "]");
    scan_tags(&tag_text, &mut pf.body_tags);

    Ok(pf)
}

/// Find `#tag` tokens, rejecting ones glued to a word char, '/', or another '#'
/// (regex crate has no lookbehind, so we check the preceding byte by hand).
fn scan_tags(text: &str, out: &mut Vec<String>) {
    let bytes = text.as_bytes();
    for cap in tag_re().captures_iter(text) {
        let start = cap.get(0).unwrap().start();
        if start > 0 {
            let prev = bytes[start - 1];
            if prev == b'/' || prev == b'#' || prev == b'_' || prev.is_ascii_alphanumeric() {
                continue;
            }
        }
        out.push(cap[1].to_string());
    }
}

/// Split a leading `---\n ... \n---` YAML block from the body. Returns (frontmatter, body).
fn split_frontmatter(raw: &str) -> (Option<&str>, &str) {
    let rest = match raw
        .strip_prefix("---\n")
        .or_else(|| raw.strip_prefix("---\r\n"))
    {
        Some(r) => r,
        None => return (None, raw),
    };
    // closing fence at start of a line
    for marker in ["\n---\n", "\n---\r\n", "\n---"] {
        if let Some(idx) = rest.find(marker) {
            let fm = &rest[..idx];
            let body = &rest[idx + marker.len()..];
            return (Some(fm), body);
        }
    }
    (None, raw)
}

/// Pull a flat string list out of a frontmatter key, handling both
/// `key: [a, b]` (inline) and a `key:` / `- item` block.
/// flat string lists only; nested/mapped YAML needs a real parser, so swap one in then.
fn fm_list(fm: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block = false;
    let prefix = format!("{key}:");
    for line in fm.lines() {
        let t = line.trim_end();
        if let Some(rest) = t.trim_start().strip_prefix(&prefix) {
            let val = rest.trim();
            in_block = false;
            if val.is_empty() {
                in_block = true; // values follow as `- item` lines
            } else if let Some(inner) = val.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                out.extend(split_inline(inner));
            } else {
                out.push(unquote(val));
            }
        } else if in_block {
            let ls = line.trim_start();
            if let Some(item) = ls.strip_prefix("- ") {
                out.push(unquote(item.trim()));
            } else if !ls.is_empty() {
                in_block = false; // a new key ended the block
            }
        }
    }
    out
}

fn split_inline(inner: &str) -> Vec<String> {
    inner
        .split(',')
        .map(|s| unquote(s.trim()))
        .filter(|s| !s.is_empty())
        .collect()
}

fn unquote(s: &str) -> String {
    s.trim_matches(|c| c == '"' || c == '\'').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pf(raw: &str) -> ParsedFile {
        // exercise the same scanning path parse_file uses, without touching disk
        let mut pf = ParsedFile::default();
        let (fm, body) = split_frontmatter(raw);
        if let Some(fm) = fm {
            pf.fm_tags = fm_list(fm, "tags");
            pf.aliases = fm_list(fm, "aliases");
        }
        let body = fence_re().replace_all(body, "");
        for cap in wiki_re().captures_iter(&body) {
            pf.wikilinks.push(RawLink {
                target: cap[1].to_string(),
                embed: cap.get(0).unwrap().as_str().starts_with('!'),
            });
        }
        let tag_text = linktarget_re().replace_all(&body, "]");
        scan_tags(&tag_text, &mut pf.body_tags);
        pf
    }

    #[test]
    fn wikilinks_and_embeds() {
        let p = pf("see [[Salt]] and [[Ingredients/Salt|the salt note]] and ![[Dashi]]");
        assert_eq!(p.wikilinks.len(), 3);
        assert!(!p.wikilinks[0].embed);
        assert!(p.wikilinks[2].embed);
        assert_eq!(p.wikilinks[1].target, "Ingredients/Salt|the salt note");
    }

    #[test]
    fn fenced_links_ignored() {
        let p = pf("real [[A]]\n```\nnot a [[Link]] here\n```\nreal [[B]]");
        let targets: Vec<_> = p.wikilinks.iter().map(|l| l.target.as_str()).collect();
        assert_eq!(targets, vec!["A", "B"]);
    }

    #[test]
    fn frontmatter_inline_tags() {
        let p = pf("---\ntags: [ingredient, pantry, fundamental]\n---\n# Salt\n#body-tag here");
        assert_eq!(p.fm_tags, vec!["ingredient", "pantry", "fundamental"]);
        assert_eq!(p.body_tags, vec!["body-tag"]);
    }

    #[test]
    fn frontmatter_block_aliases() {
        let p = pf("---\naliases:\n  - Table Salt\n  - NaCl\ntags: [x]\n---\nbody");
        assert_eq!(p.aliases, vec!["Table Salt", "NaCl"]);
        assert_eq!(p.fm_tags, vec!["x"]);
    }

    #[test]
    fn heading_hash_is_not_a_tag() {
        let p = pf("# A Heading\n## Another\nbut #realtag counts");
        assert_eq!(p.body_tags, vec!["realtag"]);
    }
}
