//! Colony event and territory adapters. Probe tones: puff 0, swarm 1, trail 2.
use super::{Effects, Identity};
use cubarium_gpu::particles::{Emitter, Kind};
use cubarium_voxel::{TICK_HZ, VoxelView};
use cubarium_voxel_fauna::{
    FaunaView,
    colony::{self, ColonyEvent},
    larva::LarvaHost,
};
use cubarium_voxel_flora::{FloraView, Site};

fn seconds(tick: u64) -> f64 {
    tick as f64 / f64::from(TICK_HZ)
}
fn seed(tick: u64, a: u64, b: u64, tone: u8) -> u32 {
    let mut x = tick ^ a.rotate_left(21) ^ b.rotate_left(43) ^ u64::from(tone);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    (x ^ (x >> 31)) as u32
}
fn site(s: Site) -> [f32; 3] {
    [s.x as f32 + 0.5, s.y as f32 + 1.0, s.z as f32 + 0.5]
}
fn host(host: LarvaHost, fauna: FaunaView<'_>, flora: FloraView<'_>) -> Option<[f32; 3]> {
    fauna
        .larvae
        .host(host)
        .map(|h| site(h.site))
        .or_else(|| match host {
            LarvaHost::Stand(id) => flora
                .stands
                .iter()
                .find(|s| s.id == id)
                .map(|s| site(s.site)),
            LarvaHost::Vine(id) => flora.cover.vine(id).map(|v| site(v.root)),
        })
}
fn unwrap_to(origin: [f32; 3], mut to: [f32; 3], width: f32) -> [f32; 3] {
    if width > 0.0 {
        to[0] = origin[0] + (to[0] - origin[0] + width * 0.5).rem_euclid(width) - width * 0.5;
    }
    to
}
fn probe(seed: u32, start_s: f64, end_s: f64, origin: [f32; 3], to: [f32; 3], tone: u8) -> Emitter {
    Emitter {
        kind: Kind::Probe,
        seed,
        start_s,
        end_s,
        weight: 0.0,
        origin,
        to,
        path: 0..0,
        count: 1,
        size_vox: 1.0,
        tone,
    }
}

pub(super) fn observe(
    fx: &mut Effects,
    world: &VoxelView<'_>,
    flora: FloraView<'_>,
    fauna: FaunaView<'_>,
    previous: Option<u64>,
) {
    let now = seconds(fauna.tick);
    for event in fauna.colony_events {
        let (tick, a, b, tone) = match *event {
            ColonyEvent::Deterred {
                tick,
                colony,
                biter,
                ..
            } if fx.config.puff => (tick, colony, biter, 0),
            ColonyEvent::Bud {
                tick,
                mother,
                daughter,
                ..
            } if fx.config.swarm => (tick, mother, daughter, 1),
            _ => continue,
        };
        let end = seconds(tick) + fx.config.probe_lifetime_s;
        if tick > fauna.tick || previous.is_some_and(|t| tick <= t) || end <= now {
            continue;
        }
        let (origin, to) = match *event {
            ColonyEvent::Deterred { biter, .. } => {
                let Some(animal) = fauna.animals.iter().find(|a| a.id == biter) else {
                    continue;
                };
                let v = world.config.voxel_m;
                let p = [
                    (animal.pose.x / v) as f32,
                    (animal.pose.y_m / v) as f32,
                    (animal.pose.z / v) as f32,
                ];
                (p, p)
            }
            ColonyEvent::Bud { from, to, .. } => {
                let (Some(from), Some(to)) = (host(from, fauna, flora), host(to, fauna, flora))
                else {
                    continue;
                };
                (from, unwrap_to(from, to, world.config.width as f32))
            }
        };
        fx.admit(
            probe(seed(tick, a, b, tone), seconds(tick), end, origin, to, tone),
            Identity::Event,
            Vec::new(),
            now,
        );
    }
    if !fx.config.trail {
        return;
    }
    #[cfg(test)]
    {
        fx.grounds_calls += 1;
    }
    for ground in colony::grounds(&fauna, &flora, world) {
        for hunted in ground.hosts {
            let origin = site(ground.nest);
            let to = unwrap_to(origin, site(hunted.site), world.config.width as f32);
            // P3 supplies the selected nest/trunk/ground/host route and density.
            let b = match hunted.host {
                LarvaHost::Stand(id) => id,
                LarvaHost::Vine(id) => id,
            };
            fx.admit(
                probe(
                    seed(0, ground.colony, b, 2),
                    now,
                    f64::INFINITY,
                    origin,
                    to,
                    2,
                ),
                Identity::Trail(ground.colony, hunted.host),
                vec![origin, to],
                now,
            );
        }
    }
}
