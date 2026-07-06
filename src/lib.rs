//! climdg as a library: the graph model, the force layout, the vault parser, and the
//! terminal viewer.
//!
//! The `climdg` binary is a thin CLI over this crate. Other terminal apps can embed
//! the viewer without spawning a subprocess by rendering a [`tui::GraphView`] into a
//! `Rect` they own: build it from the same JSON `--export-json` emits
//! ([`tui::GraphView::from_graph_json`]), draw it with [`tui::GraphView::render`],
//! feed it keys with [`tui::GraphView::handle_key`], and open the notes it reports
//! ([`tui::ViewEvent::Open`]) through your own door. The widget owns no terminal
//! setup and no event loop, so it composes inside a host's own draw and input loop.

pub mod graph;
pub mod layout;
pub mod parse;
pub mod tui;
