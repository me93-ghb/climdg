# climdg

Terminal markdown-graph viewer. Reads a folder of markdown notes, builds the
wikilink/markdown-link graph, and (eventually) draws it as an interactive
force-directed graph in the terminal.

## Status: Phase 7 — full interactive viewer (done)

Walks a vault, lays out the link graph, draws it (ratatui Canvas, Braille), and
drives it modally: focus navigation, ego-graph drilling, note preview, `$EDITOR`,
and incremental fuzzy search. `--export-*` is headless; piped output prints a
text summary.

Keys: `hjkl` move · `o`/`Enter` drill in · `Esc`/`O`/`Backspace` drill out ·
`Space` preview (then `j`/`k`/Ctrl-d/u scroll) · `/` fuzzy search (focus tracks
the best match; `Enter` commit, `Esc` cancel) · `n`/`N` cycle matches · `e` edit
in `$VISUAL`/`$EDITOR` · `q`/`Ctrl-C` quit.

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

## Next: Phase 8 — config + keymap + polish (TOML, NO_COLOR, --cell-aspect, help overlay).
