//! The terminal viewer: Braille render, focus, and modal navigation.
//!
//! One focused node (starts at the most-connected hub); hjkl moves focus to the
//! nearest node within a 45° cone. Focus + neighbors are highlighted and labeled;
//! focus-incident edges are brightened, the rest faded. `o` drills into the focused
//! node's ego-graph and `O` back out, via a stack of views cut from the master graph.
//! Also here: the preview pane, incremental fuzzy search, and the help overlay.

use crate::graph::{Edge, Graph, Node, NodeKind};
use crate::layout::{layout, LayoutParams};
use ratatui::{
    crossterm::{
        event::{self, Event, KeyCode, KeyEvent, KeyModifiers},
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    },
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    symbols::Marker,
    text::Line,
    widgets::{
        canvas::{Canvas, Circle, Line as CanvasLine},
        Block, Clear, Paragraph, Wrap,
    },
    DefaultTerminal, Frame,
};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy)]
enum Dir {
    Left,
    Down,
    Up,
    Right,
}

impl Dir {
    /// Unit vector in layout space (y increases upward, matching the Canvas).
    fn vec(self) -> (f64, f64) {
        match self {
            Dir::Left => (-1.0, 0.0),
            Dir::Right => (1.0, 0.0),
            Dir::Up => (0.0, 1.0),
            Dir::Down => (0.0, -1.0),
        }
    }
}

/// A view in the drill stack: an owned (sub)graph, the focused node within it,
/// and a map from local node index back to the master graph's node id.
struct View {
    graph: Graph,
    focus: usize,
    to_master: Vec<usize>,
}

/// The focused note's content, shown in the preview pane. Some => Preview mode.
struct Preview {
    title: String,
    body: String,
    lines: u16,
    scroll: u16,
}

impl Preview {
    fn max_scroll(&self) -> u16 {
        self.lines.saturating_sub(1)
    }
}

/// Interaction mode. Search keeps the in-progress query; Preview owns its pane state.
enum Mode {
    Normal,
    Preview(Preview),
    Search(String),
    Help,
}

/// Runtime options for the viewer.
pub struct ViewerOpts {
    pub ego_hops: usize,
    pub seed: u64,
    pub colors: bool,             // false => NO_COLOR / --color never: monochrome
    pub cell_aspect: Option<f64>, // None => auto-detect, fall back to 2.0
    pub palette: Palette,         // the graph's colours (a host can supply its own theme)
}

/// The colours the graph draws with. `Default` is climdg's built-in scheme; a caller
/// can override any field, or a host can supply a whole palette to match its own
/// theme. Ignored under `colors: false` (monochrome). climdg picks the colours from
/// whatever it is given — it never learns where they came from.
#[derive(Clone, Copy)]
pub struct Palette {
    pub focus: Color,      // the focused node (and its label)
    pub neighbor: Color,   // nodes adjacent to focus (and their labels)
    pub note: Color,       // a note node
    pub tag: Color,        // a tag node
    pub ghost: Color,      // a dangling-link node
    pub edge: Color,       // an edge not touching focus
    pub focus_edge: Color, // an edge incident to focus
}

impl Default for Palette {
    fn default() -> Palette {
        Palette {
            focus: Color::White,
            neighbor: Color::LightYellow,
            note: Color::Cyan,
            tag: Color::Magenta,
            ghost: Color::DarkGray,
            edge: Color::DarkGray,
            focus_edge: Color::Yellow,
        }
    }
}

/// A note the viewer asks the host to act on, returned by [`GraphView::handle_key`].
/// The host decides what "open" means: the `climdg` binary opens it in `$EDITOR`, an
/// embedding app opens it through its own door.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewEvent {
    /// The user asked to quit (`q` / Ctrl-C).
    Quit,
    /// The user asked to open this note (a vault-relative path).
    Open(String),
}

/// An embeddable graph viewer: it owns the graph, the drill stack, and the
/// interaction mode, and knows how to draw itself into an arbitrary `Rect` and
/// process one key. It owns no terminal setup and no event loop, so a host can
/// render it inside its own draw and drive it from its own input loop. [`run`] is
/// the standalone full-screen driver built on top of it.
pub struct GraphView {
    master: Graph,
    root: PathBuf,
    opts: ViewerOpts,
    cell_aspect: f64,
    vault_display: String,
    stack: Vec<View>,
    mode: Mode,
    matches: Vec<usize>, // last search results (current-view indices), for n/N
    match_idx: usize,
    saved_focus: usize, // focus to restore if a search is cancelled
}

impl GraphView {
    /// Wrap an already-laid-out graph. `root` is used only to read note bodies for
    /// the preview and to label the view.
    pub fn new(master: Graph, root: PathBuf, opts: ViewerOpts) -> GraphView {
        let cell_aspect = resolve_cell_aspect(opts.cell_aspect);
        let vault_display = root.display().to_string();
        let stack = vec![root_view(&master)];
        GraphView {
            master,
            root,
            opts,
            cell_aspect,
            vault_display,
            stack,
            mode: Mode::Normal,
            matches: Vec::new(),
            match_idx: 0,
            saved_focus: 0,
        }
    }

    /// Build a viewer from a prebuilt graph JSON (the schema `--export-json` emits):
    /// parse, validate, recompute degrees, lay it out, then wrap it. This is the seam
    /// a host uses to supply its own model instead of a walked vault dir.
    pub fn from_graph_json(
        json: &str,
        root: PathBuf,
        opts: ViewerOpts,
    ) -> Result<GraphView, String> {
        let mut g = Graph::from_json(json).map_err(|e| format!("invalid graph JSON: {e}"))?;
        g.validate()?;
        g.recompute_degrees();
        layout(
            &mut g,
            &LayoutParams {
                seed: opts.seed,
                iterations: 500,
                ..Default::default()
            },
        );
        Ok(GraphView::new(g, root, opts))
    }

    /// The root the viewer resolves note paths against (a host opening a note needs it).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Draw the viewer into `area` of `frame`. The preview pane and help overlay lay
    /// themselves out inside `area`, so it composes cleanly in a host's cell.
    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let v = self.stack.last().expect("stack is never empty");
        ui(
            frame,
            area,
            &v.graph,
            &self.vault_display,
            v.focus,
            self.stack.len(),
            &self.mode,
            self.matches.len(),
            self.opts.colors,
            self.cell_aspect,
            self.opts.palette,
        );
    }

    /// Process one key, mutating the view. Returns an event the host must act on
    /// (open a note, or quit); `None` when the key was handled internally.
    pub fn handle_key(&mut self, k: KeyEvent) -> Option<ViewEvent> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        // Ctrl-C always quits, even mid-search.
        if k.code == KeyCode::Char('c') && ctrl {
            return Some(ViewEvent::Quit);
        }
        let mut transition: Option<Mode> = None;
        let mut event: Option<ViewEvent> = None;
        // Take the mode out so its data can be mutated alongside the other fields.
        let mut mode = std::mem::replace(&mut self.mode, Mode::Normal);
        match &mut mode {
            Mode::Normal => match k.code {
                KeyCode::Char('q') => event = Some(ViewEvent::Quit),
                KeyCode::Char('h') | KeyCode::Left => move_focus(&mut self.stack, Dir::Left),
                KeyCode::Char('j') | KeyCode::Down => move_focus(&mut self.stack, Dir::Down),
                KeyCode::Char('k') | KeyCode::Up => move_focus(&mut self.stack, Dir::Up),
                KeyCode::Char('l') | KeyCode::Right => move_focus(&mut self.stack, Dir::Right),
                KeyCode::Char(' ') => {
                    transition = Some(Mode::Preview(load_preview(
                        &self.root,
                        current_node(&self.stack),
                    )));
                }
                KeyCode::Char('e') => {
                    if let Some(rel) = current_node(&self.stack).path.clone() {
                        event = Some(ViewEvent::Open(rel));
                    }
                }
                KeyCode::Enter | KeyCode::Char('o') => {
                    let center = {
                        let v = self.stack.last().expect("stack is never empty");
                        v.to_master[v.focus]
                    };
                    self.stack.push(ego_view(
                        &self.master,
                        center,
                        self.opts.ego_hops,
                        self.opts.seed,
                    ));
                    self.matches.clear(); // indices no longer valid in the new view
                }
                KeyCode::Char('O') | KeyCode::Backspace => {
                    if self.stack.len() > 1 {
                        self.stack.pop();
                        self.matches.clear();
                    }
                }
                KeyCode::Char('/') => {
                    self.saved_focus = self.stack.last().expect("stack is never empty").focus;
                    self.matches.clear();
                    transition = Some(Mode::Search(String::new()));
                }
                KeyCode::Char('n') => {
                    jump_match(&mut self.stack, &self.matches, &mut self.match_idx, 1)
                }
                KeyCode::Char('N') => {
                    jump_match(&mut self.stack, &self.matches, &mut self.match_idx, -1)
                }
                KeyCode::Char('?') => transition = Some(Mode::Help),
                _ => {}
            },
            Mode::Preview(p) => match k.code {
                KeyCode::Char('q') => event = Some(ViewEvent::Quit),
                KeyCode::Char(' ') | KeyCode::Esc => transition = Some(Mode::Normal),
                KeyCode::Char('j') | KeyCode::Down => p.scroll = (p.scroll + 1).min(p.max_scroll()),
                KeyCode::Char('k') | KeyCode::Up => p.scroll = p.scroll.saturating_sub(1),
                KeyCode::Char('d') if ctrl => p.scroll = (p.scroll + 10).min(p.max_scroll()),
                KeyCode::Char('u') if ctrl => p.scroll = p.scroll.saturating_sub(10),
                KeyCode::Char('e') => {
                    if let Some(rel) = current_node(&self.stack).path.clone() {
                        event = Some(ViewEvent::Open(rel));
                    }
                }
                _ => {}
            },
            // Incremental fuzzy finder: focus tracks the best match live as you type.
            Mode::Search(query) => match k.code {
                KeyCode::Esc => {
                    set_focus(&mut self.stack, self.saved_focus); // cancel: restore
                    self.matches.clear();
                    transition = Some(Mode::Normal);
                }
                KeyCode::Enter => {
                    self.match_idx = 0;
                    transition = Some(Mode::Normal); // commit: keep matches for n/N
                }
                KeyCode::Backspace => {
                    query.pop();
                    self.matches = search(
                        &self.stack.last().expect("stack is never empty").graph,
                        query,
                    );
                    apply_top_match(&mut self.stack, &self.matches);
                }
                KeyCode::Char(c) => {
                    query.push(c);
                    self.matches = search(
                        &self.stack.last().expect("stack is never empty").graph,
                        query,
                    );
                    apply_top_match(&mut self.stack, &self.matches);
                }
                _ => {}
            },
            // Help overlay: q/Ctrl-C quit, any other key dismisses.
            Mode::Help => match k.code {
                KeyCode::Char('q') => event = Some(ViewEvent::Quit),
                _ => transition = Some(Mode::Normal),
            },
        }
        self.mode = transition.unwrap_or(mode);
        event
    }

    /// After a host opens the focused note, refresh the preview if it is showing (the
    /// file may have changed). A no-op outside preview mode.
    pub fn reload_preview(&mut self) {
        if matches!(self.mode, Mode::Preview(_)) {
            self.mode = Mode::Preview(load_preview(&self.root, current_node(&self.stack)));
        }
    }
}

/// Take over the terminal and run the standalone navigation loop over a [`GraphView`].
/// `master` is the whole-vault graph (already laid out); ego views are cut from it.
pub fn run(master: &Graph, vault: &Path, opts: ViewerOpts) -> io::Result<()> {
    let mut view = GraphView::new(master.clone(), vault.to_path_buf(), opts);
    let mut terminal = ratatui::init(); // raw mode + alt screen + panic-restore hook
    let result = drive(&mut terminal, &mut view);
    ratatui::restore();
    result
}

/// The standalone input loop: draw, read a key, act on what the view reports —
/// opening notes in `$EDITOR` here (an embedding host opens them its own way).
fn drive(terminal: &mut DefaultTerminal, view: &mut GraphView) -> io::Result<()> {
    loop {
        terminal.draw(|f| {
            let area = f.area();
            view.render(f, area);
        })?;
        let Event::Key(k) = event::read()? else {
            continue;
        };
        match view.handle_key(k) {
            Some(ViewEvent::Quit) => return Ok(()),
            Some(ViewEvent::Open(rel)) => {
                let root = view.root().to_path_buf();
                edit_file(terminal, &root, &rel)?;
                view.reload_preview();
            }
            None => {}
        }
    }
}

/// Cell height/width ratio (≈2.0). Use the override, else the terminal's reported
/// pixel size (TIOCGWINSZ via window_size), else the 1:2 default.
fn resolve_cell_aspect(override_: Option<f64>) -> f64 {
    if let Some(a) = override_ {
        return a.clamp(0.5, 4.0);
    }
    if let Ok(ws) = ratatui::crossterm::terminal::window_size() {
        if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 {
            let cell_w = ws.width as f64 / ws.columns as f64;
            let cell_h = ws.height as f64 / ws.rows as f64;
            if cell_w > 0.0 {
                return (cell_h / cell_w).clamp(0.5, 4.0);
            }
        }
    }
    2.0 // 1:2 default when the terminal doesn't report pixel size
}

fn set_focus(stack: &mut [View], focus: usize) {
    if let Some(v) = stack.last_mut() {
        if focus < v.graph.nodes.len() {
            v.focus = focus;
        }
    }
}

fn apply_top_match(stack: &mut [View], matches: &[usize]) {
    if let Some(&first) = matches.first() {
        set_focus(stack, first);
    }
}

/// Move to the next/prev (`step` ±1) committed search match, wrapping.
fn jump_match(stack: &mut [View], matches: &[usize], idx: &mut usize, step: isize) {
    if matches.is_empty() {
        return;
    }
    let len = matches.len();
    *idx = ((*idx as isize + step).rem_euclid(len as isize)) as usize;
    set_focus(stack, matches[*idx]);
}

/// Rank node labels against a fuzzy query, best first. Empty query => no matches.
fn search(graph: &Graph, query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(i32, usize)> = graph
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| fuzzy_score(query, &n.label).map(|s| (s, i)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1))); // high score first, stable by id
    scored.into_iter().map(|(_, i)| i).collect()
}

/// Subsequence fuzzy score (case-insensitive): all query chars must appear in order.
/// Rewards a start-of-label match and contiguous runs; penalizes longer labels.
fn fuzzy_score(query: &str, label: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let l: Vec<char> = label.to_lowercase().chars().collect();
    let mut qi = 0;
    let mut score = 0i32;
    let mut last: Option<usize> = None;
    for (li, &lc) in l.iter().enumerate() {
        if qi < q.len() && lc == q[qi] {
            if li == 0 {
                score += 10;
            }
            if last == Some(li.wrapping_sub(1)) {
                score += 5; // contiguous with the previous match
            }
            score += 1;
            last = Some(li);
            qi += 1;
        }
    }
    (qi == q.len()).then(|| score - l.len() as i32 / 4)
}

fn current_node(stack: &[View]) -> &Node {
    let v = stack.last().expect("stack is never empty");
    &v.graph.nodes[v.focus]
}

fn move_focus(stack: &mut [View], dir: Dir) {
    let v = stack.last_mut().expect("stack is never empty");
    if let Some(next) = nearest_in_direction(&v.graph, v.focus, dir) {
        v.focus = next;
    }
}

/// Read the focused note's content into a Preview. Non-file nodes get a placeholder.
fn load_preview(vault: &Path, node: &Node) -> Preview {
    let body = match (&node.path, node.kind) {
        (Some(rel), _) => std::fs::read_to_string(vault.join(rel))
            .unwrap_or_else(|e| format!("(could not read {rel}: {e})")),
        (None, NodeKind::Ghost) => "(dangling link — no file to preview)".to_string(),
        (None, NodeKind::Tag) => "(tag node — no file)".to_string(),
        (None, _) => String::new(),
    };
    Preview {
        title: node.label.clone(),
        lines: body.lines().count() as u16,
        body,
        scroll: 0,
    }
}

/// Suspend the TUI, open `rel` in $VISUAL/$EDITOR (OS default fallback), then resume.
fn edit_file(terminal: &mut DefaultTerminal, vault: &Path, rel: &str) -> io::Result<()> {
    let fallback = if cfg!(windows) { "notepad" } else { "vi" };
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| fallback.to_string());
    // split on whitespace (handles "code -w"); no shell-quoting/globbing.
    let mut parts = editor.split_whitespace();
    let Some(prog) = parts.next() else {
        return Ok(());
    };
    let args: Vec<&str> = parts.collect();

    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen)?;
    let _ = Command::new(prog).args(&args).arg(vault.join(rel)).status();
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    terminal.clear()
}

/// Whole-vault root view: the master graph as-is, focus at the hub.
fn root_view(master: &Graph) -> View {
    View {
        graph: master.clone(),
        focus: most_connected(master),
        to_master: (0..master.nodes.len()).collect(),
    }
}

/// Build the ego-graph of `center`: center + its `hops`-hop neighborhood in the
/// master graph, re-indexed into a fresh sub-graph with its own local layout.
fn ego_view(master: &Graph, center: usize, hops: usize, seed: u64) -> View {
    let adj = adjacency(master);
    let mut visible = vec![center]; // center first
    let mut seen: HashSet<usize> = HashSet::from([center]);
    let mut frontier = vec![center];
    for _ in 0..hops {
        let mut next = Vec::new();
        for &u in &frontier {
            for &w in &adj[u] {
                if seen.insert(w) {
                    visible.push(w);
                    next.push(w);
                }
            }
        }
        frontier = next;
    }

    let local_of: HashMap<usize, usize> =
        visible.iter().enumerate().map(|(i, &m)| (m, i)).collect();
    let mut nodes: Vec<Node> = visible
        .iter()
        .enumerate()
        .map(|(i, &m)| {
            let src = &master.nodes[m];
            Node {
                id: i,
                kind: src.kind,
                label: src.label.clone(),
                path: src.path.clone(),
                degree: 0,
                x: 0.0,
                y: 0.0,
            }
        })
        .collect();
    let mut edges = Vec::new();
    for e in &master.edges {
        if let (Some(&s), Some(&t)) = (local_of.get(&e.source), local_of.get(&e.target)) {
            edges.push(Edge {
                source: s,
                target: t,
                weight: e.weight,
                kind: e.kind,
            });
        }
    }
    for e in &edges {
        nodes[e.source].degree += 1;
        nodes[e.target].degree += 1;
    }

    let mut graph = Graph { nodes, edges };
    layout(
        &mut graph,
        &LayoutParams {
            seed,
            ..Default::default()
        },
    );
    View {
        graph,
        focus: local_of[&center],
        to_master: visible,
    }
}

/// Undirected adjacency lists over the master graph.
fn adjacency(graph: &Graph) -> Vec<Vec<usize>> {
    let mut adj = vec![Vec::new(); graph.nodes.len()];
    for e in &graph.edges {
        adj[e.source].push(e.target);
        adj[e.target].push(e.source);
    }
    adj
}

/// Node id of the highest-degree node — the default focus / "home".
fn most_connected(graph: &Graph) -> usize {
    graph
        .nodes
        .iter()
        .enumerate()
        .max_by_key(|(_, n)| n.degree)
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// Nearest node to `from` lying within a 45° cone around `dir`. None if the cone is empty.
fn nearest_in_direction(graph: &Graph, from: usize, dir: Dir) -> Option<usize> {
    let f = graph.nodes.get(from)?;
    let (dx, dy) = dir.vec();
    let mut best = None;
    let mut best_dist = f64::INFINITY;
    for n in &graph.nodes {
        if n.id == from {
            continue;
        }
        let (vx, vy) = (n.x - f.x, n.y - f.y);
        let proj = vx * dx + vy * dy; // forward distance along dir
        if proj <= 1e-9 {
            continue; // behind or sideways
        }
        let perp = (vx - proj * dx).hypot(vy - proj * dy);
        if perp > proj {
            continue; // outside the 45° cone (perp/proj > tan 45° = 1)
        }
        let dist = (vx * vx + vy * vy).sqrt();
        if dist < best_dist {
            best_dist = dist;
            best = Some(n.id);
        }
    }
    best
}

/// Set of node ids adjacent to `focus` (either edge direction).
fn neighbors_of(graph: &Graph, focus: usize) -> HashSet<usize> {
    let mut set = HashSet::new();
    for e in &graph.edges {
        if e.source == focus {
            set.insert(e.target);
        } else if e.target == focus {
            set.insert(e.source);
        }
    }
    set
}

/// Render one frame (the in-module tests drive this directly via TestBackend).
/// `depth` is the drill-stack depth (1 = whole vault); `match_count` is the live
/// search-result count (shown only in Search mode).
#[allow(clippy::too_many_arguments)]
fn ui(
    frame: &mut Frame,
    area: Rect,
    graph: &Graph,
    vault: &str,
    focus: usize,
    depth: usize,
    mode: &Mode,
    match_count: usize,
    colors: bool,
    cell_aspect: f64,
    palette: Palette,
) {
    let [main, status] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);

    // Preview open => graph shares the row with a right-hand pane.
    let graph_area = if let Mode::Preview(p) = mode {
        let [left, pane] =
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
                .areas(main);
        let block = Block::bordered().title(format!(" {} ", p.title));
        frame.render_widget(
            Paragraph::new(p.body.clone())
                .block(block)
                .wrap(Wrap { trim: false })
                .scroll((p.scroll, 0)),
            pane,
        );
        left
    } else {
        main
    };

    let neighbors = neighbors_of(graph, focus);
    let (xh, yh) = bounds(graph_area, cell_aspect);
    let max_label = max_label_width(graph_area.width);
    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([-xh, xh])
        .y_bounds([-yh, yh])
        .paint(|ctx| {
            for e in &graph.edges {
                let touches = e.source == focus || e.target == focus;
                let a = &graph.nodes[e.source];
                let b = &graph.nodes[e.target];
                ctx.draw(&CanvasLine {
                    x1: a.x,
                    y1: a.y,
                    x2: b.x,
                    y2: b.y,
                    color: edge_color(palette, colors, touches),
                });
            }
            ctx.layer(); // nodes over edges
            for n in &graph.nodes {
                let is_focus = n.id == focus;
                let r = if is_focus {
                    radius(n.degree) + 0.02
                } else {
                    radius(n.degree)
                };
                ctx.draw(&Circle {
                    x: n.x,
                    y: n.y,
                    radius: r,
                    color: node_color(palette, colors, n.kind, is_focus, neighbors.contains(&n.id)),
                });
            }
            ctx.layer(); // labels over nodes
            for (n, color) in label_set(graph, focus, &neighbors, palette) {
                ctx.print(
                    n.x,
                    n.y + radius(n.degree) + 0.03,
                    Line::from(truncate_label(&n.label, max_label)).fg(if colors {
                        color
                    } else {
                        Color::Reset
                    }),
                );
            }
        });
    frame.render_widget(canvas, graph_area);

    let focus_label = graph
        .nodes
        .get(focus)
        .map(|n| n.label.as_str())
        .unwrap_or("—");
    let bar = match mode {
        Mode::Help => " HELP · any key to close · q quit ".to_string(),
        Mode::Preview(_) => format!(
            " PREVIEW · {} · {} · j/k scroll · Space close · e edit · q quit ",
            vault, focus_label,
        ),
        Mode::Search(query) => format!(
            " SEARCH /{}▏ · {} match{} · Enter jump · n/N cycle · Esc cancel ",
            query,
            match_count,
            if match_count == 1 { "" } else { "es" },
        ),
        Mode::Normal => {
            let scope = if depth > 1 {
                format!("ego·{focus_label} (depth {depth})")
            } else {
                "whole vault".to_string()
            };
            format!(
                " NORMAL · {} · {} · focus: {} · {}n/{}e · hjkl move · o drill · / search · Space preview · ? help · q quit ",
                vault, scope, focus_label, graph.nodes.len(), graph.edges.len(),
            )
        }
    };
    // REVERSED is monochrome-safe (an attribute, not a color), so it works under NO_COLOR.
    frame.render_widget(
        Paragraph::new(bar).style(Style::new().add_modifier(Modifier::REVERSED)),
        status,
    );

    if let Mode::Help = mode {
        render_help(frame, main);
    }
}

const HELP_LINES: &[&str] = &[
    "hjkl / arrows   move focus to nearest node",
    "o / Enter       drill into ego-graph",
    "O / Backspace   drill out",
    "Space           toggle preview pane",
    "j/k Ctrl-d/u    scroll preview",
    "/               fuzzy search (Enter jump, Esc cancel)",
    "n / N           next / prev search match",
    "e               open note in $EDITOR",
    "?               this help",
    "q / Ctrl-C      quit",
];

/// Centered help overlay listing the keybindings.
fn render_help(frame: &mut Frame, area: Rect) {
    let w = 56u16.min(area.width);
    let h = (HELP_LINES.len() as u16 + 2).min(area.height);
    let popup = centered(area, w, h);
    let body = HELP_LINES.join("\n");
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(body).block(Block::bordered().title(" keys ")),
        popup,
    );
}

/// Rect of size w×h centered within `area` (clamped to it).
fn centered(area: Rect, w: u16, h: u16) -> Rect {
    Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w.min(area.width),
        height: h.min(area.height),
    }
}

/// Edge color, honoring monochrome mode. Focus-incident edges read brighter.
fn edge_color(palette: Palette, colors: bool, touches_focus: bool) -> Color {
    if !colors {
        Color::Reset
    } else if touches_focus {
        palette.focus_edge
    } else {
        palette.edge
    }
}

/// Node color by role/kind, honoring monochrome mode (focus stays distinct via size + label).
fn node_color(
    palette: Palette,
    colors: bool,
    kind: NodeKind,
    is_focus: bool,
    is_neighbor: bool,
) -> Color {
    if !colors {
        return Color::Reset;
    }
    if is_focus {
        palette.focus
    } else if is_neighbor {
        palette.neighbor
    } else {
        match kind {
            NodeKind::Note => palette.note,
            NodeKind::Tag => palette.tag,
            NodeKind::Ghost => palette.ghost,
        }
    }
}

/// Labels to draw: the focus (white) plus its nearest neighbors (yellow).
/// Capped so a high-degree hub doesn't bury the canvas in overlapping text.
fn label_set<'a>(
    graph: &'a Graph,
    focus: usize,
    neighbors: &HashSet<usize>,
    palette: Palette,
) -> Vec<(&'a Node, Color)> {
    let mut out = Vec::new();
    let Some(f) = graph.nodes.get(focus) else {
        return out;
    };
    out.push((f, palette.focus));

    let mut near: Vec<&Node> = neighbors
        .iter()
        .filter_map(|&i| graph.nodes.get(i))
        .collect();
    near.sort_by(|a, b| {
        let da = (a.x - f.x).hypot(a.y - f.y);
        let db = (b.x - f.x).hypot(b.y - f.y);
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    });
    // A handful of nearest labels keeps a dense graph readable; more just collide.
    near.truncate(6);
    out.extend(near.into_iter().map(|n| (n, palette.neighbor)));
    out
}

/// Symmetric half-extents that keep a unit circle visually round.
/// `cell_aspect` = cell height/width (≈2). The data x:y range must match the area's
/// physical pixel ratio (width·cell_w : height·cell_h = width : height·cell_aspect).
fn bounds(area: Rect, cell_aspect: f64) -> (f64, f64) {
    const R: f64 = 1.15; // layout normalized to max extent 1, plus margin
    let ratio = area.width.max(1) as f64 / (area.height.max(1) as f64 * cell_aspect);
    if ratio >= 1.0 {
        (R * ratio, R)
    } else {
        (R, R / ratio)
    }
}

/// Node radius in data units, log-ish so hubs don't dwarf everything.
fn radius(degree: usize) -> f64 {
    0.02 + 0.013 * (degree as f64).sqrt()
}

/// Widest label the canvas can carry. A name may span a third of the graph before
/// it starts sweeping across its neighbors; on a roomy terminal that leaves most
/// note titles intact, and the floor keeps narrow terminals from ellipsizing every
/// label down to an unreadable stub.
fn max_label_width(area_width: u16) -> usize {
    (area_width as usize / 3).max(14)
}

/// Shorten an over-long label to `max` display chars with an ellipsis, so labels
/// don't run into each other on a dense graph.
fn truncate_label(label: &str, max: usize) -> String {
    if label.chars().count() <= max {
        label.to_string()
    } else {
        let keep: String = label.chars().take(max.saturating_sub(1)).collect();
        format!("{keep}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{build, BuildOpts};
    use crate::layout::{layout, LayoutParams};
    use crate::parse::{ParsedFile, RawLink};
    use ratatui::{backend::TestBackend, Terminal};

    fn star() -> Graph {
        // hub A linked from B, C, D
        let files = vec!["A.md".into(), "B.md".into(), "C.md".into(), "D.md".into()];
        let link = |t: &str| ParsedFile {
            wikilinks: vec![RawLink {
                target: t.into(),
                embed: false,
            }],
            ..Default::default()
        };
        let parsed = vec![ParsedFile::default(), link("A"), link("A"), link("A")];
        build(
            &files,
            &parsed,
            &BuildOpts {
                tags_as_nodes: false,
                ghost: false,
                embeds: false,
            },
        )
    }

    fn embed_opts() -> ViewerOpts {
        ViewerOpts {
            ego_hops: 1,
            seed: 42,
            colors: true,
            cell_aspect: Some(2.0),
            palette: Palette::default(),
        }
    }

    #[test]
    fn palette_threads_through_the_colour_helpers() {
        let p = Palette {
            focus_edge: Color::Red,
            note: Color::Blue,
            ..Palette::default()
        };
        assert_eq!(
            edge_color(p, true, true),
            Color::Red,
            "focus edge uses the palette"
        );
        assert_eq!(
            node_color(p, true, NodeKind::Note, false, false),
            Color::Blue
        );
        // Monochrome still overrides the palette.
        assert_eq!(
            node_color(p, false, NodeKind::Note, false, false),
            Color::Reset
        );
        assert_eq!(edge_color(p, false, true), Color::Reset);
    }

    #[test]
    fn truncate_label_ellipsizes_only_when_too_long() {
        assert_eq!(truncate_label("Emulsions", 14), "Emulsions");
        assert_eq!(truncate_label("Caramelized Onions", 14), "Caramelized O…");
        assert_eq!(truncate_label("short", 3), "sh…");
    }

    #[test]
    fn label_width_scales_with_the_canvas_but_never_below_the_floor() {
        // A roomy terminal shows a typical note title in full.
        assert_eq!(max_label_width(160), 53);
        assert_eq!(
            truncate_label("Creaming Butter and Sugar", max_label_width(160)),
            "Creaming Butter and Sugar"
        );
        // A narrow one falls back to the floor rather than a one-word stub.
        assert_eq!(max_label_width(24), 14);
        assert_eq!(max_label_width(0), 14);
    }

    fn press(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    /// The embed API end to end: build from the export-json schema, draw into a
    /// sub-rect (not the whole frame), and report Open/Quit from keys.
    #[test]
    fn graph_view_embeds_from_json_renders_into_a_subrect_and_reports_events() {
        let json = star().to_json();
        let mut view = GraphView::from_graph_json(&json, PathBuf::from("."), embed_opts()).unwrap();

        // Draw into a cell inside an 80x24 screen — proves it honours the given area.
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| view.render(f, Rect::new(20, 2, 40, 18)))
            .unwrap();

        // Focus starts at the hub (a note with a path), so `e` asks to open it.
        match view.handle_key(press('e')) {
            Some(ViewEvent::Open(rel)) => assert!(rel.ends_with(".md"), "opened {rel}"),
            other => panic!("e should open a note, got {other:?}"),
        }
        // Navigation is internal (no event); q quits.
        assert_eq!(
            view.handle_key(press('o')),
            None,
            "drill-in is handled internally"
        );
        assert_eq!(view.handle_key(press('q')), Some(ViewEvent::Quit));
    }

    #[test]
    fn focus_starts_at_hub() {
        let g = star();
        // A (id 0) is linked by B, C, D => highest degree
        assert_eq!(most_connected(&g), 0);
    }

    #[test]
    fn cone_picks_nearest_in_that_direction() {
        // hand-place 4 nodes around a center node 0
        let mut g = star();
        let pos = [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0)];
        for (n, (x, y)) in g.nodes.iter_mut().zip(pos) {
            n.x = x;
            n.y = y;
        }
        assert_eq!(nearest_in_direction(&g, 0, Dir::Right), Some(1));
        assert_eq!(nearest_in_direction(&g, 0, Dir::Left), Some(2));
        assert_eq!(nearest_in_direction(&g, 0, Dir::Up), Some(3));
        assert_eq!(nearest_in_direction(&g, 0, Dir::Down), None); // nothing below
    }

    #[test]
    fn neighbors_are_adjacent_only() {
        let g = star();
        let nb = neighbors_of(&g, 0);
        assert_eq!(nb.len(), 3); // B, C, D
        assert!(!nb.contains(&0));
    }

    #[test]
    fn renders_with_focus_without_panic() {
        let mut g = star();
        layout(&mut g, &LayoutParams::default());
        let focus = most_connected(&g);
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| {
            let a = f.area();
            ui(
                f,
                a,
                &g,
                "test-vault",
                focus,
                1,
                &Mode::Normal,
                0,
                true,
                2.0,
                Palette::default(),
            );
        })
        .unwrap();
        let content: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            content.contains("NORMAL"),
            "status bar should show the mode"
        );
        assert!(content.contains("focus:"), "status bar should show focus");
        assert!(
            content
                .chars()
                .any(|c| ('\u{2800}'..='\u{28FF}').contains(&c)),
            "expected braille glyphs"
        );
    }

    #[test]
    fn help_overlay_lists_keys() {
        let mut g = star();
        layout(&mut g, &LayoutParams::default());
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| {
            let a = f.area();
            ui(
                f,
                a,
                &g,
                "test-vault",
                0,
                1,
                &Mode::Help,
                0,
                true,
                2.0,
                Palette::default(),
            );
        })
        .unwrap();
        let content: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(content.contains("keys"), "help overlay should be titled");
        assert!(
            content.contains("fuzzy search"),
            "help should list bindings"
        );
    }

    #[test]
    fn renders_monochrome_without_panic() {
        let mut g = star();
        layout(&mut g, &LayoutParams::default());
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        // colors=false must not panic and still draw the graph
        term.draw(|f| {
            let a = f.area();
            ui(
                f,
                a,
                &g,
                "test-vault",
                0,
                1,
                &Mode::Normal,
                0,
                false,
                2.0,
                Palette::default(),
            );
        })
        .unwrap();
        let content: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(content
            .chars()
            .any(|c| ('\u{2800}'..='\u{28FF}').contains(&c)));
    }

    #[test]
    fn wider_cells_widen_x_range() {
        let area = Rect {
            x: 0,
            y: 0,
            width: 80,
            height: 24,
        };
        let (x_square, _) = bounds(area, 2.0);
        let (x_wide, _) = bounds(area, 1.0); // taller-looking cells => more x range to stay round
        assert!(
            x_wide > x_square,
            "smaller cell_aspect should widen the x range"
        );
    }

    #[test]
    fn preview_pane_renders_content_and_mode() {
        let mut g = star();
        layout(&mut g, &LayoutParams::default());
        let mode = Mode::Preview(Preview {
            title: "A".to_string(),
            body: "salt is a flavor amplifier\nand a preservative".to_string(),
            lines: 2,
            scroll: 0,
        });
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| {
            let a = f.area();
            ui(
                f,
                a,
                &g,
                "test-vault",
                0,
                1,
                &mode,
                0,
                true,
                2.0,
                Palette::default(),
            );
        })
        .unwrap();
        let content: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            content.contains("PREVIEW"),
            "status bar should show preview mode"
        );
        assert!(
            content.contains("amplifier"),
            "pane should show the note body"
        );
    }

    #[test]
    fn search_mode_renders_query_prompt() {
        let mut g = star();
        layout(&mut g, &LayoutParams::default());
        let mode = Mode::Search("ab".to_string());
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| {
            let a = f.area();
            ui(
                f,
                a,
                &g,
                "test-vault",
                0,
                1,
                &mode,
                3,
                true,
                2.0,
                Palette::default(),
            );
        })
        .unwrap();
        let content: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            content.contains("SEARCH /ab"),
            "status should echo the query"
        );
        assert!(
            content.contains("3 matches"),
            "status should show match count"
        );
    }

    #[test]
    fn fuzzy_matches_subsequence_and_ranks() {
        // exact prefix beats scattered subsequence; non-subsequence is None
        assert!(
            fuzzy_score("salt", "Salt").unwrap()
                > fuzzy_score("salt", "Sweet Almond Loaf Tart").unwrap()
        );
        assert_eq!(fuzzy_score("zzz", "Salt"), None);
        assert!(fuzzy_score("", "Salt").is_some()); // empty query trivially matches
    }

    #[test]
    fn search_ranks_best_label_first() {
        let files = vec![
            "Salt.md".into(),
            "Sourdough Loaf.md".into(),
            "Olive Oil.md".into(),
        ];
        let parsed = vec![
            ParsedFile::default(),
            ParsedFile::default(),
            ParsedFile::default(),
        ];
        let g = build(
            &files,
            &parsed,
            &BuildOpts {
                tags_as_nodes: false,
                ghost: false,
                embeds: false,
            },
        );
        let hits = search(&g, "salt");
        assert_eq!(g.nodes[hits[0]].label, "Salt");
    }

    #[test]
    fn jump_match_cycles_and_wraps() {
        let mut stack = vec![View {
            graph: star(),
            focus: 0,
            to_master: (0..4).collect(),
        }];
        let matches = vec![1, 2, 3];
        let mut idx = 0;
        jump_match(&mut stack, &matches, &mut idx, 1); // -> matches[1] = node 2
        assert_eq!((idx, stack[0].focus), (1, 2));
        jump_match(&mut stack, &matches, &mut idx, -1); // -> matches[0] = node 1
        assert_eq!((idx, stack[0].focus), (0, 1));
        jump_match(&mut stack, &matches, &mut idx, -1); // wrap -> matches[2] = node 3
        assert_eq!((idx, stack[0].focus), (2, 3));
        jump_match(&mut stack, &[], &mut idx, 1); // empty: no-op
        assert_eq!(stack[0].focus, 3);
    }

    #[test]
    fn apply_top_match_focuses_best_hit() {
        let mut stack = vec![View {
            graph: star(),
            focus: 0,
            to_master: (0..4).collect(),
        }];
        apply_top_match(&mut stack, &[2, 0, 1]);
        assert_eq!(stack[0].focus, 2);
        apply_top_match(&mut stack, &[]); // no matches: focus unchanged
        assert_eq!(stack[0].focus, 2);
    }

    #[test]
    fn dangling_node_preview_is_a_placeholder() {
        let p = load_preview(
            Path::new("/nonexistent"),
            &Node {
                id: 0,
                kind: NodeKind::Ghost,
                label: "Ghost".into(),
                path: None,
                degree: 0,
                x: 0.0,
                y: 0.0,
            },
        );
        assert!(
            p.body.contains("dangling"),
            "ghost preview should explain there is no file"
        );
        assert_eq!(p.max_scroll(), 0);
    }

    #[test]
    fn ego_of_hub_includes_all_neighbors() {
        let g = star(); // hub 0 + leaves 1,2,3
        let v = ego_view(&g, 0, 1, 42);
        assert_eq!(v.graph.nodes.len(), 4); // hub + 3 neighbors
        assert_eq!(v.to_master[v.focus], 0); // focus maps back to the hub
        assert_eq!(v.graph.edges.len(), 3); // all spokes preserved
    }

    #[test]
    fn ego_of_leaf_is_just_leaf_and_hub() {
        let g = star();
        let v = ego_view(&g, 1, 1, 42); // leaf id 1 -> {leaf, hub}
        assert_eq!(v.graph.nodes.len(), 2);
        let masters: HashSet<usize> = v.to_master.iter().copied().collect();
        assert_eq!(masters, HashSet::from([1, 0]));
    }

    #[test]
    fn ego_two_hops_reaches_sibling_leaves() {
        let g = star();
        // from a leaf, 2 hops = leaf -> hub -> other leaves => whole star
        let v = ego_view(&g, 1, 2, 42);
        assert_eq!(v.graph.nodes.len(), 4);
    }
}
