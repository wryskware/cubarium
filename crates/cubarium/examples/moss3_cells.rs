//! Export level-ground specimen cells for inspecting footprint, relief and colour.
use anyhow::Result;
use clap::Parser;
use cubarium::voxel::cover_looks::{self, Cell, Colours, CoverLook, Env, FaceIn, Level, NEAR, Neighbours};
use cubarium::voxel::stand::{
    CUSHION_CROWN_SRGB, CUSHION_HEART_SRGB, CUSHION_WOOD_SRGB,
    PAD_CROWN_SRGB, PAD_HEART_SRGB, PAD_WOOD_SRGB,
};
use cubarium_voxel_flora::{Site, Species};
use std::{fs::File, io::{BufWriter, Write}, path::PathBuf};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    out: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    std::fs::create_dir_all(&args.out)?;
    for id in ["AM-1", "AM-3", "AM-3-blue", "S-B", "SC-3", "SC-3-pair"] {
        let preset = cover_looks::moss::cushions::preset(id).map(|mut look| {
            look.field.periods = [512; 2];
            look
        });
        let look = preset.as_ref().map(|s| s as &dyn CoverLook)
            .unwrap_or_else(|| cover_looks::by_name(id).expect("registered look"));
        let species = look.species()[0];
        let (wood, crown, heart, refuge) = if species == Species::Velvetpad {
            (PAD_WOOD_SRGB, PAD_CROWN_SRGB, PAD_HEART_SRGB, 0.30)
        } else {
            (CUSHION_WOOD_SRGB, CUSHION_CROWN_SRGB, CUSHION_HEART_SRGB, 0.40)
        };
        for (row, fill) in [("normal", 1.), ("half", (1. + refuge) / 2.), ("grazed", refuge)] {
            let mut out = BufWriter::new(File::create(args.out.join(format!("moss3-{id}-{row}.cells")))?);
            let mut cells: Vec<Cell> = Vec::new();
            for z in 0..8 {
                for x in 0..12 {
                    let face = FaceIn {
                        site: Site { x: 396 + x, y: 25, z: 305 + z }, species, fill,
                        cover: 1., size: 1., moisture: 1., cured: false, defence: 0.,
                        stripped: row == "grazed", parcel: 0., colours: Colours { wood, crown, heart, straw: crown },
                    };
                    for i in 0..16 {
                        let (sx, sz) = (i % 4, i / 4);
                        let uv = [sx, sz].map(|n| (n as f32 + 0.5) / 4.);
                        let paint = look.ground_colour(&face, uv).unwrap_or(0);
                        writeln!(out, "G {} {} {paint}", x * 8 + sx * 2, z * 8 + sz * 2)?;
                    }
                    cells.clear();
                    let neighbours = Neighbours { cover: [[1.; 3]; 3], rise: [[0; 3]; 3] };
                    look.cells(&face, &neighbours, Level::Near, &Env::default(), &mut cells);
                    for cell in &cells {
                        writeln!(out, "C {} {} {} {}", x as i32 * NEAR + cell.at[0],
                            cell.at[1], z as i32 * NEAR + cell.at[2], cell.rgb)?;
                    }
                }
            }
            out.flush()?;
        }
    }
    Ok(())
}
