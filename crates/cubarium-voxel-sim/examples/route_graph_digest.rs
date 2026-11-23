//! Compare fresh walking graphs on the generated wide preset across revisions.
//! Pass a directory to also write the colonist's sorted lists for a set diff.
use cubarium_voxel::{Preset, World};

use cubarium_voxel_fauna::{FaunaConfig, Founder, RouteGraph};
use std::collections::BTreeSet;
use std::io::{BufWriter, Write};

type Pair = (u64, u64);

fn hash(words: impl IntoIterator<Item = u64>) -> u64 {
    words.into_iter().flat_map(u64::to_le_bytes).fold(
        0xcbf29ce484222325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3),
    )
}

fn pairs(g: &RouteGraph) -> (BTreeSet<Pair>, BTreeSet<Pair>) {
    let mut edges = BTreeSet::new();
    let mut lines = BTreeSet::new();
    for a in g.nodes() {
        let mut columns = BTreeSet::new();
        for b in g.neighbours(a) {
            let site = g.faces[b];
            // On wide every edge crosses one column. Two such hops cannot land
            // in an adjacent column, so the public walk cannot use a detour here.
            assert!(columns.insert((site.x, site.z)), "ambiguous line probe at {:?}", g.faces[a]);
            if a < b {
                let edge = (g.node_key(a), g.node_key(b));
                edges.insert(edge);
                if g.walk_line_to(a, g.centre(a), g.centre(b), b) {
                    lines.insert(edge);
                }
            }
        }
    }
    (edges, lines)
}

fn main() -> std::io::Result<()> {
    let dump = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let fauna = FaunaConfig::default();
    println!("seed,lineage,up,down,nodes,edges,lines,node_hash,edge_hash,line_hash");
    for seed in [1, 2] {
        let mut config = Preset::find("wide").expect("wide preset").config();
        config.seed = seed;
        let world = World::new(config);
        let view = world.view();
        for founder in Founder::ALL {
            let phys = fauna.founder(founder);
            let step = phys.step_limits(view.config.voxel_m);
            let g = fauna.walking_graph(&view, phys);
            let (edges, lines) = pairs(&g);
            let nodes = g.nodes().map(|i| g.node_key(i)).collect::<BTreeSet<_>>();
            let name = match founder {
                Founder::Chorister => "veilhound",
                _ => founder.name(),
            };
            println!(
                "{seed},{name},{},{},{},{},{},{:016x},{:016x},{:016x}",
                step.up, step.down, nodes.len(), edges.len(), lines.len(),
                hash(nodes), hash(edges.iter().flat_map(|&(a, b)| [a, b])),
                hash(lines.iter().flat_map(|&(a, b)| [a, b])),
            );
            if let Some(dir) = dump.as_ref().filter(|_| founder == Founder::Colonist) {
                for (name, list) in [("edges", edges), ("lines", lines)] {
                    let mut out = BufWriter::new(std::fs::File::create(dir.join(format!("seed{seed}-{name}")))?);
                    for (a, b) in list {
                        writeln!(out, "{a},{b}")?;
                    }
                    out.flush()?;
                }
            }
        }
    }
    Ok(())
}
