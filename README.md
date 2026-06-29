# climdg

Terminal markdown-graph viewer. Reads a folder of markdown notes, builds the
wikilink/markdown-link graph, and (eventually) draws it as an interactive
force-directed graph in the terminal.

## Status: Phase 6 — render + nav + drill + preview/$EDITOR (done)

Walks a vault, lays out the link graph, draws it (ratatui Canvas, Braille),
moves a focus cursor with `hjkl`, drills into a node's ego-graph with `o`/`Enter`
(`Esc`/`O`/`Backspace` out), previews the focused note with `Space` (a scrollable
side pane; `j`/`k`/Ctrl-d/u scroll, `Space`/`Esc` close), and opens it in
`$VISUAL`/`$EDITOR` (fallback `vi`) with `e`. `--export-*` is headless; piped
output prints a text summary.

Keys: `hjkl` move · `o`/`Enter` drill in · `Esc`/`O`/`Backspace` drill out ·
`Space` preview · `e` edit · `q`/`Ctrl-C` quit.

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

## Next: Phase 7 — fuzzy search over node labels (`/`, `n`/`N`).
