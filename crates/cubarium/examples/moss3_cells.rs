use anyhow::Result;
use cubarium::voxel::{cover_looks::*,stand::*};
use cubarium_voxel_flora::{Site, Species};
use std::{fs::File, io::{BufWriter, Write}};
fn main()->Result<()> {
    let d="/build/scratch/LOOK-MOSS";
    for id in ["AM-1","AM-3","AM-3-blue","S-B","SC-3"] {
        let study = moss::cushions::preset(id).map(|mut s| { s.field.periods=[512;2]; s });
        let look = study.as_ref().map(|s| s as &dyn CoverLook).unwrap_or_else(|| by_name(id).unwrap());
        let sp=look.species()[0];
        let (ox,oz,wood,crown,heart)=if sp==Species::Velvetpad {(396,305,PAD_WOOD_SRGB,PAD_CROWN_SRGB,PAD_HEART_SRGB)}else{(233,17,CUSHION_WOOD_SRGB,CUSHION_CROWN_SRGB,CUSHION_HEART_SRGB)};
        for (row,fill,stripped) in [("normal",1.,false),("half",if sp==Species::Velvetpad {0.65} else {0.70},false),("grazed",if sp==Species::Velvetpad {0.30} else {0.40},true)] {
            let mut out=BufWriter::new(File::create(format!("{d}/moss3-{id}-{row}.cells"))?);
            for z in 0..8 { for x in 0..12 {
                let f=FaceIn { site:Site{x:ox+x,y:30,z:oz+z},species:sp,cover:1.,fill,size:1.,moisture:1.,cured:false,defence:0.,stripped,parcel:0.,
                    colours:Colours{wood,crown,heart,straw:crown}};
                for sz in 0..4 { for sx in 0..4 {
                    let uv=[(sx as f32+0.5)/4.,(sz as f32+0.5)/4.];
                    let paint=look.ground_colour(&f,uv).unwrap_or(0);
                    writeln!(out,"G {} {} {paint}",x*8+sx*2,z*8+sz*2)?;
                }}
                let mut cells=Vec::new();
                look.cells(&f,&Neighbours{cover:[[1.;3];3],rise:[[0;3];3]},Level::Near,&Env::default(),&mut cells);
                for c in cells { writeln!(out,"C {} {} {} {}",x as i32*8+c.at[0],c.at[1],z as i32*8+c.at[2],c.rgb)?; }
            }}
        }
    }
    Ok(())
}
