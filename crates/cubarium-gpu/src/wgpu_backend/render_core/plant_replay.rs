//! Headless colour and pick comparisons on one immutable published plant feed.
use super::{CoreLook, CoreView, Gpu, RenderCore, Result, VoxelRenderer};
use crate::wgpu_backend::life_feed::read_words;

pub struct PlantReplay {
    pub size: (u32, u32),
    /// Reference first. The full surface retains the ID, depth and emission words.
    pub frames: [(Vec<u8>, Vec<[u32; 4]>); 2],
    pub clock: f32,
    pub growing: usize,
    pub fading: usize,
    pub tip_range: [f32; 2],
}

impl RenderCore {
    /// The caller holds the hosted sink lock, including while reading the live ranges.
    pub fn replay_plant_visibility(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, view: &CoreView,
        look: CoreLook, size: (u32, u32), plant: &str, cull: &str) -> Result<PlantReplay> {
        let draw = self.life.life_draw.as_ref().ok_or_else(|| anyhow::anyhow!("no published plant feed"))?;
        let clock = draw.clock;
        let dir = read_words(gpu, &draw.out.offsets, draw.out.offsets.size())?;
        let cells = read_words(gpu, &draw.out.cells, draw.out.cells.size())?;
        let cap = draw.out.slot_cap as usize;
        let tips = read_words(gpu, &draw.slots, 4 * u64::from(draw.out.slots))?;
        let mut tip_range = [f32::INFINITY, f32::NEG_INFINITY];
        let (mut growing, mut fading) = (0, 0);
        for (slot, &tip) in tips.iter().enumerate() {
            let base = dir[slot] as usize;
            let len = dir[2 * cap + 1 + slot] as usize;
            if len == 0 { continue; }
            let tip = f32::from_bits(tip);
            tip_range = [tip_range[0].min(tip), tip_range[1].max(tip)];
            for c in cells[4 * base..4 * (base + len)].chunks_exact(4) {
                let elapsed = clock - f32::from_bits(c[2]);
                if elapsed > 0.0 && elapsed < draw.grow_s {
                    if c[1] & 0x80000 == 0 { growing += 1; } else { fading += 1; }
                }
            }
        }
        let mut reference = self.life.reference_visibility(gpu, plant, cull)?;
        let render = |core: &mut Self| -> Result<_> {
            core.reset_history();
            let (rgba, _) = core.render(gpu, renderer, view, look, size)?;
            Ok((rgba, core.read_surface(gpu)?))
        };
        self.life.swap_visibility(&mut reference);
        let before = render(self);
        self.life.swap_visibility(&mut reference);
        let frames = [before?, render(self)?];
        Ok(PlantReplay { size, frames, clock, growing, fading, tip_range })
    }
}
