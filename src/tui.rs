//! Phase 3: static Braille render of the laid-out graph (ratatui Canvas).
//! No navigation yet — draws the frozen layout and quits on q/Esc/Ctrl-C.

use crate::graph::{Graph, Node, NodeKind};
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    symbols::Marker,
    text::Line,
    widgets::{
        canvas::{Canvas, Circle, Line as CanvasLine},
        Paragraph,
    },
    DefaultTerminal, Frame,
};

/// Take over the terminal, draw the graph, and block until the user quits.
pub fn run(graph: &Graph, vault: &str) -> std::io::Result<()> {
    let mut terminal = ratatui::init(); // sets raw mode + alt screen + panic-restore hook
    let result = event_loop(&mut terminal, graph, vault);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, graph: &Graph, vault: &str) -> std::io::Result<()> {
    loop {
        terminal.draw(|f| ui(f, graph, vault))?;
        // Static view: only redraw on input; the only inputs that matter are quit + resize.
        if let Event::Key(k) = event::read()? {
            let quit = matches!(k.code, KeyCode::Char('q') | KeyCode::Esc)
                || (k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL));
            if quit {
                return Ok(());
            }
        }
    }
}

/// Render one frame: the graph canvas above a one-line status bar.
/// Public so the headless TestBackend test can drive it without a real terminal.
pub fn ui(frame: &mut Frame, graph: &Graph, vault: &str) {
    let [main, status] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());

    let (xh, yh) = bounds(main);
    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([-xh, xh])
        .y_bounds([-yh, yh])
        .paint(|ctx| {
            for e in &graph.edges {
                let a = &graph.nodes[e.source];
                let b = &graph.nodes[e.target];
                ctx.draw(&CanvasLine {
                    x1: a.x,
                    y1: a.y,
                    x2: b.x,
                    y2: b.y,
                    color: Color::Indexed(238),
                });
            }
            ctx.layer(); // nodes paint over edges
            for n in &graph.nodes {
                let color = match n.kind {
                    NodeKind::Note => Color::Cyan,
                    NodeKind::Tag => Color::Magenta,
                    NodeKind::Ghost => Color::DarkGray,
                };
                ctx.draw(&Circle { x: n.x, y: n.y, radius: radius(n.degree), color });
            }
            ctx.layer(); // labels paint over nodes
            for n in label_set(graph) {
                ctx.print(
                    n.x,
                    n.y + radius(n.degree) + 0.03,
                    Line::from(n.label.clone()).fg(Color::Gray),
                );
            }
        });
    frame.render_widget(canvas, main);

    let notes = graph.nodes.iter().filter(|n| n.kind == NodeKind::Note).count();
    let bar = format!(
        " climdg · {} · {} nodes / {} edges ({} notes) · static view · q quit ",
        vault,
        graph.nodes.len(),
        graph.edges.len(),
        notes,
    );
    // fixed colors; honor NO_COLOR / <256-color degrade in phase 8 (polish).
    frame.render_widget(
        Paragraph::new(bar).style(Style::new().bg(Color::Indexed(236)).fg(Color::White)),
        status,
    );
}

/// Symmetric half-extents that keep a unit circle visually round.
/// Braille gives 2×4 dots per cell and a cell is ~1:2 (w:h), so dots are ~square;
/// we widen the longer screen axis's data range to match the dot aspect.
fn bounds(area: Rect) -> (f64, f64) {
    const R: f64 = 1.15; // layout is normalized to max extent 1; a little margin
    let dot_w = area.width.max(1) as f64 * 2.0;
    let dot_h = area.height.max(1) as f64 * 4.0;
    let aspect = dot_w / dot_h;
    if aspect >= 1.0 {
        (R * aspect, R)
    } else {
        (R, R / aspect)
    }
}

/// Node radius in data units, log-ish so hubs don't dwarf everything.
fn radius(degree: usize) -> f64 {
    0.02 + 0.013 * (degree as f64).sqrt()
}

/// Which nodes get a text label: the top hubs plus every ghost (there are few).
fn label_set(graph: &Graph) -> Vec<&Node> {
    let mut notes: Vec<&Node> = graph.nodes.iter().filter(|n| n.kind == NodeKind::Note).collect();
    notes.sort_by(|a, b| b.degree.cmp(&a.degree));
    notes.truncate(6);
    notes.extend(graph.nodes.iter().filter(|n| n.kind == NodeKind::Ghost));
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{build, BuildOpts};
    use crate::layout::{layout, LayoutParams};
    use crate::parse::{ParsedFile, RawLink};
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn renders_without_panic_and_draws_graph() {
        let files = vec!["A.md".into(), "B.md".into(), "C.md".into()];
        let link = |t: &str| ParsedFile {
            wikilinks: vec![RawLink { target: t.into(), embed: false }],
            ..Default::default()
        };
        let parsed = vec![ParsedFile::default(), link("A"), link("A")];
        let mut g = build(&files, &parsed, &BuildOpts { tags_as_nodes: false, ghost: true, embeds: false });
        layout(&mut g, &LayoutParams::default());

        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| ui(f, &g, "test-vault")).unwrap();

        let content: String = term.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(content.contains("climdg"), "status bar should render the app name");
        assert!(content.contains("3 nodes"), "status bar should report node count");
        assert!(
            content.chars().any(|c| ('\u{2800}'..='\u{28FF}').contains(&c)),
            "expected braille glyphs from drawn nodes/edges"
        );
    }
}
