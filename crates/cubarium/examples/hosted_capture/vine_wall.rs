//! Choose an exposed patch of rock where a close camera can see contrasting growth stages.
use super::{Flora, Shot, World};
use std::collections::BTreeMap;

pub fn shot(world: &World, flora: &Flora) -> Option<Shot> {
    let view = world.view();
    let mut groups = BTreeMap::new();
    let mut total = [0u32; 3];
    for d in flora.view().cover.face_draws() {
        let f = d.face;
        let leaf = if d.dormant { 0. } else { d.leafiness };
        let stage = if leaf <= 0. {
            0
        } else if leaf < 0.5 {
            1
        } else {
            2
        };
        total[stage] += 1;
        let (dx, dy, dz) = f.dir.offset();
        if dy != 0 {
            continue;
        }
        // A shallow, elevated sight line from the face back toward the eye.
        let clear = (1..=18).all(|step| {
            view.config
                .index_at(
                    i64::from(f.x) + dx * step,
                    f.y + (step / 3) as u32,
                    i64::from(f.z) + dz * step,
                )
                .is_some_and(|i| !view.material[i].is_solid())
        });
        if !clear {
            continue;
        }
        let key = (f.x / 10, f.y / 8, f.z / 10, dx, dz);
        let (counts, sum) = groups.entry(key).or_insert(([0u32; 3], [0u64; 3]));
        counts[stage] += 1;
        for (i, n) in [f.x, f.y, f.z].into_iter().enumerate() {
            sum[i] += u64::from(n);
        }
    }
    let ((_, _, _, dx, dz), (counts, sum)) = groups.into_iter().max_by_key(|(_, (n, _))| {
        (
            n.iter().filter(|&&v| v > 1).count(),
            n[0].min(n[1]).min(n[2]),
            n.iter().sum::<u32>(),
        )
    })?;
    let n = counts.iter().sum::<u32>() as f32;
    let focus = sum.map(|v| v as f32 / n + 0.5);
    eprintln!(
        "vine wall: bare / partial (below saturation) / full in save {total:?}, clear facing cluster {counts:?}, focus {focus:?}"
    );
    Some(Shot {
        focus,
        yaw_deg: (-dx as f32).atan2(-dz as f32).to_degrees(),
        pitch_deg: 17.,
        across: 18.,
        perspective: true,
    })
}
