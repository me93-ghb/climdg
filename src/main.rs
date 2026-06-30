//! climdg — phase 1: walk a markdown vault, build the link graph, export it.
//! TUI/layout come later (see SPEC phases 2+). This binary parses and exports.

mod graph;
mod layout;
mod parse;
mod tui;

use clap::{Parser, ValueEnum};
use graph::{BuildOpts, Graph, NodeKind};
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
    about = "Parse a markdown vault into a graph and export it"
)]
struct Cli {
    /// Path to the vault (a folder of markdown files)
    vault: PathBuf,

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

    /// Layout RNG seed — same seed gives the same layout every run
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
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    if !cli.vault.is_dir() {
        eprintln!(
            "error: vault path is not a directory: {}",
            cli.vault.display()
        );
        return ExitCode::FAILURE;
    }

    let files = parse::discover(&cli.vault, &cli.ext, &cli.exclude);
    if files.is_empty() {
        eprintln!(
            "warning: no markdown files found under {}",
            cli.vault.display()
        );
    }

    let mut parsed = Vec::with_capacity(files.len());
    for rel in &files {
        match parse::parse_file(&cli.vault, rel) {
            Ok(pf) => parsed.push(pf),
            Err(e) => eprintln!("warning: skipping {rel}: {e}"),
        }
    }

    let opts = BuildOpts {
        tags_as_nodes: matches!(cli.tags, TagMode::Nodes),
        ghost: !cli.no_ghost,
        embeds: cli.embeds,
    };
    let mut g = graph::build(&files, &parsed, &opts);
    layout::layout(
        &mut g,
        &layout::LayoutParams {
            seed: cli.seed,
            iterations: cli.iterations,
            ..Default::default()
        },
    );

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
        summary(&g, &cli.vault.display().to_string(), true);
    } else if std::io::stdout().is_terminal() {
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
        };
        if let Err(e) = tui::run(&g, &cli.vault, opts) {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    } else {
        summary(&g, &cli.vault.display().to_string(), false);
    }
    ExitCode::SUCCESS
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
