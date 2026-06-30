# climdg

Terminal markdown-graph viewer. Reads a folder of markdown notes, builds the
wikilink/markdown-link graph, and (eventually) draws it as an interactive
force-directed graph in the terminal.

## Status: Phase 8 — polish · v0.1 feature-complete

Full interactive terminal graph viewer: parse -> seeded force layout -> Braille
render -> modal navigation (focus, ego-graph drilling, preview, `$EDITOR`, fuzzy
search), plus a help overlay, color degrade, and terminal cell-aspect handling.
All spec §13 acceptance criteria met. `--export-*` is headless; piped output
prints a text summary.

Keys: `hjkl` move · `o`/`Enter` drill in · `Esc`/`O`/`Backspace` drill out ·
`Space` preview (then `j`/`k`/Ctrl-d/u scroll) · `/` fuzzy search (focus tracks
the best match; `Enter` commit, `Esc` cancel) · `n`/`N` cycle matches · `e` edit
in `$VISUAL`/`$EDITOR` · `?` help · `q`/`Ctrl-C` quit.

Flags: `--seed`, `--iterations`, `--ego-hops`, `--tags off|nodes`, `--no-ghost`,
`--embeds`, `--exclude DIR`, `--ext`, `--color auto|always|never` (honors
`NO_COLOR`), `--cell-aspect RATIO` (auto-detected from the terminal's pixel size
via `window_size`, falling back to 2.0).

Deferred (beyond v0.1 acceptance): TOML config file (`~/.config/climdg/…`,
`.climdg.toml`) and remappable keybindings. CLI flags cover the same settings
today; a config file only adds persistence, so it waits until there's a real
need. Live file-watch/rescan is an explicit v0.1 non-goal.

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

## v0.1 complete. Possible next: TOML config + remappable keys, live rescan, richer markdown preview.
