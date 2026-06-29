# climdg

Terminal markdown-graph viewer. Reads a folder of markdown notes, builds the
wikilink/markdown-link graph, and (eventually) draws it as an interactive
force-directed graph in the terminal.

## Status: Phase 2 — parse -> graph -> force layout -> export (done)

Walks a vault, extracts notes / wikilinks / markdown links / tags, resolves
links, runs a seeded force-directed layout, and exports the positioned graph.
No TUI yet (phase 3+).

```
climdg <VAULT> [--export-json FILE] [--export-dot FILE]
               [--tags off|nodes] [--no-ghost] [--embeds]
               [--exclude DIR]... [--ext md,markdown]
               [--seed N] [--iterations N]
```

Use `-` as FILE to write to stdout. With no `--export-*`, prints a summary
(node/edge counts, top hubs, dangling links) to stderr.

```
cargo run -- ~/notes --export-json -        # graph to stdout
cargo run -- ~/notes --exclude _AI          # skip a generated-content folder
cargo test                                  # 11 unit tests (parse + resolve)
```

## Decisions worth knowing

- **Link resolution** collapses `[[Salt]]`, `[[Ingredients/Salt]]`, and
  `[[Ingredients/Salt.md]]` to one node (strip-ext exact path -> unique
  basename -> case-insensitive basename). Unresolved -> ghost node.
- **Wikilinks via regex**, not pulldown-cmark — wikilinks already need a custom
  scanner and code fences are stripped first, so one scanner covers both link
  types. Add pulldown-cmark only if rich markdown parsing is needed.
- **No Barnes–Hut** in v0.1 layout: real vaults here are ~30 nodes; naive O(n²)
  is fine until ~2k. Layout = Coulomb repulsion + Hooke springs (rest length
  grows with combined degree) + gravity + linear cooling, normalized to a unit
  box. Seeded splitmix64 PRNG (no `rand` dep) -> identical layout per seed.
- **Self-links dropped**, parallel links collapse to a weighted edge, frontmatter
  tag/alias lists are flat-string only.

## Next: Phase 3 — static Braille render (ratatui Canvas, aspect correction, status bar).
