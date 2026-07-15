//! climdg: a terminal markdown link-graph viewer. Build the graph from a vault
//! directory, or read a prebuilt one on stdin (`--graph -`) so another tool can
//! supply its own model; lay it out, then render/navigate it (or export it headless).

use clap::{Parser, ValueEnum};
use climdg::graph::{self, BuildOpts, Graph, NodeKind};
use climdg::{layout, parse, tui};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Clone, ValueEnum)]
enum TagMode {
    Off,
    Nodes,
}

#[derive(Clone, ValueEnum)]
enum ColorMode {
    Auto,
    Always,
    Never,
}

#[derive(Parser)]
#[command(
    name = "climdg",
    version,
    about = "A terminal markdown link-graph viewer (a vault directory, or a graph fed on stdin)"
)]
struct Cli {
    /// Path to the vault (a folder of markdown files). Omit when using --graph;
    /// then it is an optional root used only to open notes in $EDITOR.
    vault: Option<PathBuf>,

    /// Tag handling: ignore tags, or promote each tag to a node
    #[arg(long, value_enum, default_value = "off")]
    tags: TagMode,

    /// Hide dangling-link (ghost) nodes
    #[arg(long)]
    no_ghost: bool,

    /// Treat ![[embeds]] as edges
    #[arg(long)]
    embeds: bool,

    /// Exclude a folder by name or path prefix (repeatable), e.g. --exclude _AI
    #[arg(long, value_name = "DIR")]
    exclude: Vec<String>,

    /// Markdown extensions to include (comma-separated)
    #[arg(long, value_delimiter = ',', default_value = "md,markdown")]
    ext: Vec<String>,

    /// Layout RNG seed; the same seed gives the same layout every run
    #[arg(long, default_value_t = 42)]
    seed: u64,

    /// Force-layout iterations
    #[arg(long, default_value_t = 500)]
    iterations: u32,

    /// Neighborhood hops shown when drilling into a node's ego-graph
    #[arg(long, default_value_t = 1)]
    ego_hops: usize,

    /// Color output: auto (off if NO_COLOR), always, or never
    #[arg(long, value_enum, default_value = "auto")]
    color: ColorMode,

    /// Override the terminal cell height:width ratio (default: auto-detect, else 2.0)
    #[arg(long, value_name = "RATIO")]
    cell_aspect: Option<f64>,

    /// Write graph as JSON to FILE ("-" for stdout)
    #[arg(long, value_name = "FILE")]
    export_json: Option<String>,

    /// Write graph as Graphviz DOT to FILE ("-" for stdout)
    #[arg(long, value_name = "FILE")]
    export_dot: Option<String>,

    /// Read a prebuilt graph as JSON instead of walking a vault ("-" for stdin).
    /// The schema is what --export-json emits; climdg lays it out and renders it,
    /// so another tool can supply its own model. Layout fields may be omitted.
    #[arg(long, value_name = "FILE")]
    graph: Option<String>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let (mut g, root) = match load_graph(&cli) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    layout::layout(
        &mut g,
        &layout::LayoutParams {
            seed: cli.seed,
            iterations: cli.iterations,
            ..Default::default()
        },
    );

    let vault_display = root.display().to_string();

    // --export-* flags = headless mode. Otherwise open the TUI on a real terminal,
    // falling back to the text summary when stdout is redirected/piped.
    let headless = cli.export_json.is_some() || cli.export_dot.is_some();
    if let Some(dest) = &cli.export_json {
        if let Err(e) = write_out(dest, &g.to_json()) {
            eprintln!("error writing JSON: {e}");
            return ExitCode::FAILURE;
        }
    }
    if let Some(dest) = &cli.export_dot {
        if let Err(e) = write_out(dest, &g.to_dot()) {
            eprintln!("error writing DOT: {e}");
            return ExitCode::FAILURE;
        }
    }

    if headless {
        summary(&g, &vault_display, true);
    } else if std::io::stdout().is_terminal() {
        // A graph fed on stdin left fd 0 as a spent pipe; put the terminal (stdout,
        // a verified tty here) back on fd 0 so the key reader has a tty to read.
        #[cfg(unix)]
        if cli.graph.as_deref() == Some("-") {
            reattach_stdin_to_terminal();
        }
        let colors = match cli.color {
            ColorMode::Always => true,
            ColorMode::Never => false,
            // NO_COLOR (set and non-empty) disables color per no-color.org
            ColorMode::Auto => std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()),
        };
        let opts = tui::ViewerOpts {
            ego_hops: cli.ego_hops,
            seed: cli.seed,
            colors,
            cell_aspect: cli.cell_aspect,
            palette: tui::Palette::default(),
        };
        if let Err(e) = tui::run(&g, &root, opts) {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    } else {
        summary(&g, &vault_display, false);
    }
    ExitCode::SUCCESS
}

/// Build the graph from whichever input mode was given: a prebuilt graph fed via
/// `--graph` (stdin or a file), or a vault directory walked and parsed. Returns the
/// graph plus a root path used to open notes and label the view.
fn load_graph(cli: &Cli) -> Result<(Graph, PathBuf), String> {
    if let Some(src) = &cli.graph {
        let json = read_source(src).map_err(|e| format!("reading graph {src}: {e}"))?;
        let mut g = Graph::from_json(&json).map_err(|e| format!("invalid graph JSON: {e}"))?;
        g.validate()?;
        g.recompute_degrees();
        // A root is only needed to open notes / label the view; default to the cwd.
        let root = cli.vault.clone().unwrap_or_else(|| PathBuf::from("."));
        Ok((g, root))
    } else {
        let vault = cli
            .vault
            .as_ref()
            .ok_or("provide a vault directory, or --graph <FILE> to read a prebuilt graph")?;
        if !vault.is_dir() {
            return Err(format!(
                "vault path is not a directory: {}",
                vault.display()
            ));
        }
        let files = parse::discover(vault, &cli.ext, &cli.exclude);
        if files.is_empty() {
            eprintln!("warning: no markdown files found under {}", vault.display());
        }
        let mut parsed = Vec::with_capacity(files.len());
        for rel in &files {
            match parse::parse_file(vault, rel) {
                Ok(pf) => parsed.push(pf),
                Err(e) => eprintln!("warning: skipping {rel}: {e}"),
            }
        }
        let opts = BuildOpts {
            tags_as_nodes: matches!(cli.tags, TagMode::Nodes),
            ghost: !cli.no_ghost,
            embeds: cli.embeds,
        };
        Ok((graph::build(&files, &parsed, &opts), vault.clone()))
    }
}

/// Read a graph source: stdin for "-", else the named file.
fn read_source(src: &str) -> std::io::Result<String> {
    if src == "-" {
        use std::io::Read;
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        Ok(s)
    } else {
        std::fs::read_to_string(src)
    }
}

/// Re-point stdin (fd 0) at the terminal after a graph was piped in, so the TUI's
/// key reader has a tty on fd 0. crossterm reads keys from fd 0 when it is a tty and
/// otherwise opens `/dev/tty` itself, but that fallback fails to register the event
/// reader on some setups ("Failed to initialize input reader"). We only get here on
/// the interactive path, where stdout is already a verified tty, so we duplicate it
/// onto fd 0: same terminal, guaranteed registerable (it is the one we draw to).
#[cfg(unix)]
fn reattach_stdin_to_terminal() {
    // SAFETY: dup2 copies the stdout tty onto STDIN_FILENO; both remain valid fds
    // for the terminal. Only reached when stdout.is_terminal() already held.
    let _ = unsafe { libc::dup2(libc::STDOUT_FILENO, libc::STDIN_FILENO) };
}

fn write_out(dest: &str, content: &str) -> std::io::Result<()> {
    if dest == "-" {
        use std::io::Write;
        std::io::stdout().write_all(content.as_bytes())?;
        std::io::stdout().write_all(b"\n")
    } else {
        std::fs::write(dest, content)
    }
}

/// Human-readable validation summary, printed to stderr (so it never pollutes a piped `-` export).
fn summary(g: &Graph, vault: &str, wrote: bool) {
    let count = |k: NodeKind| g.nodes.iter().filter(|n| n.kind == k).count();
    eprintln!("\nvault: {vault}");
    eprintln!(
        "nodes: {} ({} notes, {} tags, {} ghost)",
        g.nodes.len(),
        count(NodeKind::Note),
        count(NodeKind::Tag),
        count(NodeKind::Ghost),
    );
    eprintln!("edges: {}", g.edges.len());

    let mut hubs: Vec<_> = g.nodes.iter().collect();
    hubs.sort_by(|a, b| b.degree.cmp(&a.degree).then(a.label.cmp(&b.label)));
    eprintln!("top hubs:");
    for n in hubs.iter().take(5) {
        eprintln!("  {:>3}  {}", n.degree, n.label);
    }
    let ghosts: Vec<&str> = g
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Ghost)
        .map(|n| n.label.as_str())
        .collect();
    if !ghosts.is_empty() {
        eprintln!("dangling -> {}", ghosts.join(", "));
    }
    if !wrote {
        eprintln!("(no --export-json/--export-dot given; nothing written)");
    }
}
