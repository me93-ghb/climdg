//! Force-directed layout: Coulomb repulsion + Hooke springs + gravity + cooling.
//! Repulsion is a naive O(n²) all-pairs pass, fine to ~2k nodes; past that, a
//! Barnes–Hut quadtree (θ≈0.8) is the standard next step.

use crate::graph::Graph;

pub struct LayoutParams {
    pub seed: u64,
    pub iterations: u32,
    pub repulsion: f64,
    pub spring: f64,
    pub gravity: f64,
}

impl Default for LayoutParams {
    fn default() -> Self {
        // Tuned by hand against real vaults; exposed via --seed/--iterations rather
        // than a config file, since nothing else has needed overriding yet.
        LayoutParams {
            seed: 42,
            iterations: 500,
            repulsion: 1.0,
            spring: 0.1,
            gravity: 0.05,
        }
    }
}

/// Deterministic splitmix64. All we need is reproducible seeding, so there is no `rand` dependency.
struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64 // [0, 1)
    }
}

const L0: f64 = 1.0; // base natural spring length
const DEG_SPREAD: f64 = 0.25; // how much combined degree lengthens an edge (hubs spread out)
const MIN_D2: f64 = 1e-6; // avoid div-by-zero on coincident nodes

/// Lay the graph out in place, writing `x`/`y` on every node. Deterministic for a given seed.
pub fn layout(g: &mut Graph, p: &LayoutParams) {
    let n = g.nodes.len();
    if n == 0 {
        return;
    }
    if n == 1 {
        g.nodes[0].x = 0.0;
        g.nodes[0].y = 0.0;
        return;
    }

    let mut rng = Rng(p.seed.wrapping_add(1)); // avoid the all-zero fixpoint for seed 0
    let r0 = (n as f64).sqrt();
    let mut px = vec![0.0f64; n];
    let mut py = vec![0.0f64; n];
    for i in 0..n {
        // uniform in a disk: sqrt(u) keeps it from clumping at the center
        let ang = rng.unit() * std::f64::consts::TAU;
        let rad = r0 * rng.unit().sqrt();
        px[i] = rad * ang.cos();
        py[i] = rad * ang.sin();
    }

    let degree: Vec<f64> = g.nodes.iter().map(|nd| nd.degree as f64).collect();
    // edge rest length grows with combined endpoint degree -> hubs push their neighbors out.
    let edges: Vec<(usize, usize, f64)> = g
        .edges
        .iter()
        .map(|e| {
            let rest = L0 * (1.0 + DEG_SPREAD * (degree[e.source] + degree[e.target]).sqrt());
            (e.source, e.target, rest)
        })
        .collect();

    let mut dx = vec![0.0f64; n];
    let mut dy = vec![0.0f64; n];

    for it in 0..p.iterations {
        for d in dx.iter_mut() {
            *d = 0.0;
        }
        for d in dy.iter_mut() {
            *d = 0.0;
        }

        // Coulomb repulsion between every pair: f = repulsion / d²
        for i in 0..n {
            for j in (i + 1)..n {
                let ex = px[i] - px[j];
                let ey = py[i] - py[j];
                let d2 = (ex * ex + ey * ey).max(MIN_D2);
                let d = d2.sqrt();
                let f = p.repulsion / d2;
                let (ux, uy) = (ex / d, ey / d);
                dx[i] += ux * f;
                dy[i] += uy * f;
                dx[j] -= ux * f;
                dy[j] -= uy * f;
            }
        }

        // Hooke springs along edges: f = spring * (d - rest)
        for &(a, b, rest) in &edges {
            let ex = px[b] - px[a];
            let ey = py[b] - py[a];
            let d = (ex * ex + ey * ey).max(MIN_D2).sqrt();
            let f = p.spring * (d - rest);
            let (ux, uy) = (ex / d, ey / d);
            dx[a] += ux * f;
            dy[a] += uy * f;
            dx[b] -= ux * f;
            dy[b] -= uy * f;
        }

        // gravity toward the origin keeps disconnected components from drifting away
        for i in 0..n {
            dx[i] -= p.gravity * px[i];
            dy[i] -= p.gravity * py[i];
        }

        // cooling: cap step length, shrinking linearly to ~0 so the layout freezes
        let temp = r0 * (1.0 - it as f64 / p.iterations as f64);
        for i in 0..n {
            let len = (dx[i] * dx[i] + dy[i] * dy[i]).sqrt();
            if len > 1e-9 {
                let step = len.min(temp);
                px[i] += dx[i] / len * step;
                py[i] += dy[i] / len * step;
            }
        }
    }

    normalize(&mut px, &mut py);
    for (i, nd) in g.nodes.iter_mut().enumerate() {
        nd.x = px[i];
        nd.y = py[i];
    }
}

/// Center the centroid at the origin and scale so the largest extent is 1, which gives
/// downstream rendering a predictable, seed-stable coordinate box.
fn normalize(px: &mut [f64], py: &mut [f64]) {
    let n = px.len() as f64;
    let cx = px.iter().sum::<f64>() / n;
    let cy = py.iter().sum::<f64>() / n;
    let mut max = 0.0f64;
    for i in 0..px.len() {
        px[i] -= cx;
        py[i] -= cy;
        max = max.max(px[i].abs()).max(py[i].abs());
    }
    if max > 1e-9 {
        for i in 0..px.len() {
            px[i] /= max;
            py[i] /= max;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{build, BuildOpts};
    use crate::parse::{ParsedFile, RawLink};

    fn star_graph() -> Graph {
        // hub A linked from B, C, D
        let files = vec!["A.md", "B.md", "C.md", "D.md"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>();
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

    #[test]
    fn deterministic_for_same_seed() {
        let mut a = star_graph();
        let mut b = star_graph();
        layout(&mut a, &LayoutParams::default());
        layout(&mut b, &LayoutParams::default());
        for (na, nb) in a.nodes.iter().zip(&b.nodes) {
            assert_eq!(na.x.to_bits(), nb.x.to_bits());
            assert_eq!(na.y.to_bits(), nb.y.to_bits());
        }
    }

    #[test]
    fn positions_are_finite() {
        let mut g = star_graph();
        layout(&mut g, &LayoutParams::default());
        for n in &g.nodes {
            assert!(
                n.x.is_finite() && n.y.is_finite(),
                "{} -> ({},{})",
                n.label,
                n.x,
                n.y
            );
        }
    }

    #[test]
    fn different_seed_changes_layout() {
        let mut a = star_graph();
        let mut b = star_graph();
        layout(
            &mut a,
            &LayoutParams {
                seed: 1,
                ..Default::default()
            },
        );
        layout(
            &mut b,
            &LayoutParams {
                seed: 999,
                ..Default::default()
            },
        );
        let moved = a
            .nodes
            .iter()
            .zip(&b.nodes)
            .any(|(x, y)| (x.x - y.x).abs() > 1e-9 || (x.y - y.y).abs() > 1e-9);
        assert!(moved, "different seeds should produce different layouts");
    }

    #[test]
    fn normalized_into_unit_box() {
        let mut g = star_graph();
        layout(&mut g, &LayoutParams::default());
        let max = g
            .nodes
            .iter()
            .map(|n| n.x.abs().max(n.y.abs()))
            .fold(0.0f64, f64::max);
        assert!(
            (max - 1.0).abs() < 1e-9,
            "largest extent should be 1, got {max}"
        );
    }
}
