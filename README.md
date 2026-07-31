# climdg

[![stars](https://afterglow.watch/badge/me93-ghb/climdg)](https://afterglow.watch/rankings)

An Obsidian-style markdown link-graph viewer that runs **inside your terminal**,
with modal, vim/helix-flavored navigation. Point it at a folder of notes and it
parses the links, lays the graph out with a force simulation, and draws it with
Braille subpixels, then you move around with `hjkl`.

```
climdg ~/notes
```

> Status: **v0.1**, actively developed. Tested on macOS; Linux is exercised in CI;
> Windows is experimental (see [Platform support](#platform-support)).

## Features

- Parses `[[wikilinks]]` (aliases, headings, folder-qualified), markdown
  `[](local.md)` links, and `#tags`; respects `.gitignore`.
- Force-directed layout (seeded, so the same vault lays out the same way every run).
- Braille-rendered graph with degree-sized nodes and an aspect-corrected,
  round-looking picture.
- Modal navigation: spatial focus movement, ego-graph drill in/out, note preview,
  open-in-`$EDITOR`, and incremental fuzzy search.
- Headless `--export-json` / `--export-dot` for piping into other tools.
- Reads a prebuilt graph on stdin with `--graph -` (the `--export-json` schema), so
  another tool can supply its own model and let climdg lay it out and draw it.
- Honors `NO_COLOR`; degrades cleanly on low-color terminals.

## Install

```sh
# from source (requires Rust 1.82+)
git clone https://github.com/me93-ghb/climdg
cd climdg
cargo install --path .
```

## Usage

```sh
climdg <VAULT>                      # open the interactive viewer
climdg <VAULT> --exclude _AI        # ignore a folder (e.g. generated notes)
climdg <VAULT> --tags nodes         # promote #tags to graph nodes
climdg <VAULT> --export-json -      # headless: write graph JSON to stdout
climdg <VAULT> --export-dot out.dot # headless: Graphviz (render: neato -n -Tsvg)
climdg --graph - < graph.json       # render a prebuilt graph instead of a vault
other-tool | climdg --graph -       # …fed live from another tool over a pipe
```

With `--graph`, climdg does not walk a vault: it reads the graph JSON (the schema
`--export-json` emits) and lays it out itself. Only `nodes` (`id`, `kind`, `label`)
and `edges` (`source`, `target`) are required; `degree`, `x`, `y`, `weight`, and
`kind` are optional and computed/defaulted. Node ids must be `0..n` in order. A
trailing path (`climdg --graph - <ROOT>`) sets the root used to open notes in `$EDITOR`.
Piping the graph in on stdin stays interactive: the graph is read from the pipe, then
the terminal is reattached to stdin for key input.

On a real terminal with no `--export-*`, climdg opens the TUI. When stdout is
piped/redirected it prints a text summary instead (node/edge counts, top hubs,
dangling links).

### Keybindings

| Key | Action |
|---|---|
| `h` `j` `k` `l` / arrows | move focus to the nearest node in that direction |
| `o` / `Enter` | drill into the focused node's ego-graph |
| `O` / `Backspace` | drill back out |
| `Space` | toggle the preview pane (then `j`/`k`, `Ctrl-d`/`Ctrl-u` scroll) |
| `/` | fuzzy search (focus tracks the best match; `Enter` commit, `Esc` cancel) |
| `n` / `N` | next / previous search match |
| `e` | open the focused note in `$VISUAL`/`$EDITOR` |
| `?` | help overlay |
| `q` / `Ctrl-C` | quit |

### Flags

`--seed N` · `--iterations N` · `--ego-hops N` · `--tags off|nodes` ·
`--no-ghost` · `--embeds` · `--exclude DIR` (repeatable) · `--ext md,markdown` ·
`--color auto|always|never` · `--cell-aspect RATIO`.

`--cell-aspect` overrides the terminal's character-cell height:width ratio (used
to keep circles round); by default it's auto-detected from the terminal's
reported pixel size, falling back to `2.0`.

## How it works

Parse -> graph -> force layout -> render, each layer independently testable:

- **Resolution** collapses `[[Salt]]`, `[[Ingredients/Salt]]`, and
  `[[Ingredients/Salt.md]]` to one node (strip-ext exact path -> unique basename ->
  case-insensitive basename); unresolved links become dim "ghost" nodes.
- **Layout** is Coulomb repulsion + Hooke springs (rest length grows with combined
  degree) + gravity + linear cooling, normalized to a unit box. Seeded splitmix64
  PRNG means deterministic output and no `rand` dependency. O(n²) repulsion, fine
  to a few thousand nodes.
- **Render** uses ratatui's Canvas with the Braille marker (2×4 subpixels/cell).

## Platform support

| OS | Status |
|---|---|
| macOS | Tested (primary target). |
| Linux | Builds + tests in CI; should work. Please report issues. |
| Windows | Experimental: builds in CI (non-blocking), not yet verified end-to-end. |

## Roadmap

- **Linux**: promote from "should work" to "supported" once it has real-world use.
- **Windows**: verify the TUI (raw mode, alt-screen, `$EDITOR` suspend/resume) and
  path handling end-to-end, then make CI blocking.
- TOML config (`~/.config/climdg/config.toml`, per-vault `.climdg.toml`) and
  remappable keybindings. CLI flags cover the settings today, so this is about
  persistence.
- Live file-watch / rescan (currently an explicit non-goal).
- Richer markdown rendering in the preview pane.

## Contributing

Issues and PRs welcome. CI enforces `cargo fmt --check`, `cargo clippy -D warnings`,
and `cargo test`. Run those locally before pushing. The codebase is one crate
(`parse` -> `graph` -> `layout` -> `tui`); the git history is a clean phase-by-phase
build if you want the tour.

## Star history

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://afterglow.watch/badge/me93-ghb/climdg?style=card&theme=dark">
  <img src="https://afterglow.watch/badge/me93-ghb/climdg?style=card" alt="Star history for climdg" width="420" height="150">
</picture>
