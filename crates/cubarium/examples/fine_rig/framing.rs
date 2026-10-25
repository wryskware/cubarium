//! Shared close-shot placement and cameras for both fine-rig trial arms.
use anyhow::{Context, Result, ensure};
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
use cubarium_voxel::{CellEdit, Material, World};

/// Flattest eligible disc, ties nearest the world's middle; x wraps, z does not.
/// Level to its median top through the normal terrain edit path before GPU upload.
/// The wider clearance disc is open for three metres above the highest ground.
pub fn hero(world: &mut World) -> Result<([f32; 3], String)> {
    let c = world.config();
    let unit = c.voxel_m as f32;
    let (level, clear, edge) = (2.0 / unit, 2.5 / unit, 3.5 / unit);
    let v = world.view();
    // Cache column skylines once; checking every candidate must not rescan height.
    let heights: Vec<_> = (0..c.depth).flat_map(|z| (0..c.width).map(move |x| v.surface_y(i64::from(x), z))).collect();
    let height = |x: i64, z: u32| heights[z as usize * c.width as usize + x.rem_euclid(i64::from(c.width)) as usize];
    let mut sites: Vec<_> = (0..c.depth).filter(|&z| z as f32 + 0.5 >= edge && z as f32 + 0.5 <= c.depth as f32 - edge)
        .flat_map(|z| (0..c.width).map(move |x| (x, z))).collect();
    let distance = |&(x, z): &(u32, u32)| (x as f32 + 0.5 - c.width as f32 * 0.5).powi(2) + (z as f32 + 0.5 - c.depth as f32 * 0.5).powi(2);
    sites.sort_by(|a, b| distance(a).total_cmp(&distance(b)).then_with(|| a.cmp(b)));
    let radius = clear.ceil() as i64;
    let mut best: Option<(u32, i64, u32)> = None;
    for (x, z) in sites {
        let x = i64::from(x);
        let Some(y) = height(x, z) else { continue };
        if y + 2 >= c.height || v.free_at(x, y + 1, z) > 0.0 { continue; }
        let (mut lo, mut hi) = (y, y);
        let mut level_ok = true;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if (dx * dx + dz * dz) as f32 > level * level { continue; }
                match height(x + dx, (i64::from(z) + dz) as u32) {
                    Some(h) => { lo = lo.min(h); hi = hi.max(h); }
                    None => level_ok = false,
                }
            }
        }
        if !level_ok || best.is_some_and(|b| hi - lo >= b.0) { continue; }
        let ceiling = (hi + 1 + (3.0 / unit).ceil() as u32).min(c.height);
        let mut open = true;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if (dx * dx + dz * dz) as f32 <= clear * clear
                    && v.solid_in(x + dx, (i64::from(z) + dz) as u32, hi + 1, ceiling) {
                    open = false;
                }
            }
        }
        if open { best = Some((hi - lo, x, z)); }
    }
    let (range, x, z) = best.context("no dry, unobstructed fine-rig stage with band clearance")?;
    let mut columns = Vec::new();
    for dz in -radius..=radius {
        for dx in -radius..=radius {
            if (dx * dx + dz * dz) as f32 > level * level { continue; }
            let (cx, cz) = (x + dx, (i64::from(z) + dz) as u32);
            let top = height(cx, cz).context("stage column missing ground")?;
            columns.push((cx, cz, top, v.material_at(cx, top, cz)));
        }
    }
    let mut tops: Vec<_> = columns.iter().map(|c| c.2).collect();
    tops.sort_unstable();
    let top = tops[tops.len() / 2];
    let mut edits = Vec::new();
    for (cx, cz, old_top, material) in columns {
        for y in old_top + 1..=top {
            edits.push(CellEdit { x: cx, y, z: cz, material });
        }
        for y in top + 1..=old_top {
            if v.material_at(cx, y, cz).is_solid() {
                edits.push(CellEdit { x: cx, y, z: cz, material: Material::Air });
            }
        }
    }
    let unit = c.voxel_m;
    let changed = world.apply_batch(&edits).changed;
    let foot = [x as f32 + 0.5, top as f32 + 1.0, z as f32 + 0.5];
    let note = format!("rig stage column ({x}, {z}), original range {range} voxels, median solid top {top}, level surface {} voxels ({} m), radius 2 m, {changed} cells changed", top + 1, f64::from(top + 1) * unit);
    Ok((foot, note))
}

/// Heading is atan2(x,z). The animal's left is heading - 90 degrees.
/// Camera yaw is the look direction, opposite the eye's bearing: left = heading + 90.
pub fn camera(body: [f32; 3], heading: f32, length: f32, walk: bool, t: f64) -> CoreCamera {
    let left_yaw = heading.to_degrees() + 90.0;
    let (offset, pitch, distance) = if walk { (-45.0 + 90.0 * (t / 6.0) as f32, 20.0, 3.0) } else { (30.0, 12.0, 2.5) };
    CoreCamera::perspective(body, left_yaw + offset, pitch, 35.0, distance * length)
}

/// Check every film camera, including the orbit endpoint, before filming.
pub fn check(world: &World, body: [f32; 3], heading: f32, length: f32) -> Result<()> {
    for (walk, frames) in [(true, 360), (false, 240)] {
        for f in 0..=frames {
            let eye = camera(body, heading, length, walk, f64::from(f) / 60.0).eye();
            ensure!(eye[2] >= 0.0 && eye[2] < world.config().depth as f32, "rig camera outside band: {eye:?}");
            let y = super::ground(world, eye[0], eye[2]).context("rig camera over missing ground")?;
            ensure!(eye[1] > y, "rig camera below ground: {eye:?}, ground {y}");
        }
    }
    Ok(())
}
