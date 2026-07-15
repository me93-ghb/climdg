# Security Policy

## Supported versions

climdg is pre-1.0.
Fixes land on the latest release; nothing is backported.

| Version | Supported |
| ------- | --------- |
| 0.1.x   | ✅        |
| < 0.1   | ❌        |

## Reporting a vulnerability

Please use GitHub's [private vulnerability reporting](https://github.com/me93-ghb/climdg/security/advisories/new) rather than opening a public issue.

This is a spare-time project and there is no SLA.
Expect an acknowledgement within about a week.
If a report is valid I will say so and fix it, and if I do not think it is a vulnerability I will say that too, with reasons.

## What climdg touches

climdg reads local files and draws them in a terminal.
It makes no network requests and never executes anything from a vault.
There is one `unsafe` block: a `dup2` that hands the terminal back to stdin after a graph is piped in.

Two inputs cross a trust boundary.

**Vault markdown** is parsed for links and tags.
A hostile or malformed note should produce a wrong graph at worst, never a crash and never a read outside the vault root.
Symlinks are not followed, so a vault cannot use one to pull in a file from elsewhere; a symlinked note shows up as a dangling link instead.

**Graph JSON** fed via `--graph`, or via `GraphView::from_graph_json` if you embed the widget, is an external model supplied by another tool.
It is validated before the layout or the renderer touches it: ids must be `0..n` in order, every edge must reference a node in range, and every node path must stay inside the vault.
That last check matters because the preview pane and `$EDITOR` open `vault.join(path)`, and an absolute path or a `..` component would otherwise reach any file you can read.

Getting past any of those checks is worth reporting.

## Not vulnerabilities

`$VISUAL`/`$EDITOR` is split on whitespace and executed directly, without a shell, so no quoting or globbing is applied.
Whatever you point it at runs with your privileges.
That is the intended behaviour.

Anything that requires an attacker to already control your vault contents *and* your environment is out of scope, since at that point they can run their own editor anyway.
