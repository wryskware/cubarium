//! Colony event and territory adapters. Probe tones: puff 0, swarm 1, trail 2.
use super::{Effects, Identity};
use cubarium_gpu::particles::{Class, Emitter, EmitterId, Kind, Schedule};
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
/// Relative displacement on the shortest continuous lap; the anchor stays canonical.
pub(super) fn relative(anchor: [f32; 3], to: [f32; 3], width: f32) -> [f32; 3] {
    let mut delta = std::array::from_fn(|i| to[i] - anchor[i]);
    if width > 0.0 {
        delta[0] = (delta[0] + width * 0.5).rem_euclid(width) - width * 0.5;
    }
    delta
}
fn probe(
    seed: u32,
    start_s: f64,
    life_s: f32,
    anchor: [f32; 3],
    to: [f32; 3],
    tone: u8,
) -> Emitter {
    Emitter {
        id: EmitterId(0),
        kind: Kind::Probe,
        class: if tone == 2 {
            Class::Stream
        } else {
            Class::Event
        },
        seed,
        schedule: if tone == 2 {
            Schedule::Repeat {
                period_s: life_s,
                life_s,
            }
        } else {
            Schedule::Once { life_s }
        },
        start_s,
        stop_s: None,
        weight: 0.0,
        anchor,
        to,
        path: None,
        count: 1,
        size_vox: 1.0,
        // P2 Probes only occupy the anchor/endpoint support. P3 expands this for motion.
        bound_vox: to.iter().map(|x| x * x).sum::<f32>().sqrt() + 1.0,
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
    let life_s = fx.config.probe_lifetime_s as f32;
    if !life_s.is_finite() || life_s <= 0.0 {
        return;
    }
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
        let end = seconds(tick) + f64::from(life_s);
        if tick > fauna.tick || previous.is_some_and(|t| tick <= t) || end <= now {
            continue;
        }
        let (origin, to) = match *event {
            ColonyEvent::Deterred { biter, .. } => {
                let Some(animal) = fauna.animals.iter().find(|a| a.id == biter) else {
                    continue;
                };
                let v = world.config.voxel_m;
                // Events have ids, not historical poses. Capture the first observed
                // position once; after skipped snapshots this approximates the event site.
                let p = [
                    ((animal.pose.x / v) as f32).rem_euclid(world.config.width as f32),
                    (animal.pose.y_m / v) as f32,
                    (animal.pose.z / v) as f32,
                ];
                (p, [0.0; 3])
            }
            ColonyEvent::Bud { from, to, .. } => {
                let (Some(from), Some(to)) = (host(from, fauna, flora), host(to, fauna, flora))
                else {
                    continue;
                };
                (from, relative(from, to, world.config.width as f32))
            }
        };
        let mut emitter = probe(
            seed(tick, a, b, tone),
            seconds(tick),
            life_s,
            origin,
            to,
            tone,
        );
        // Once emits only at start_s. Timestamp its ecological fade before the cohort
        // expires; stop_s still means births stop, never that living particles vanish.
        emitter.stop_s = Some(end - f64::from(fx.fade_s.max(0.0)).min(f64::from(life_s) * 0.5));
        fx.admit(emitter, Identity::Event, Vec::new());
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
            let to = relative(origin, site(hunted.site), world.config.width as f32);
            // P3 supplies the selected nest/trunk/ground/host route and density.
            let b = match hunted.host {
                LarvaHost::Stand(id) => id,
                LarvaHost::Vine(id) => id,
            };
            fx.admit(
                probe(seed(0, ground.colony, b, 2), now, life_s, origin, to, 2),
                Identity::Trail(ground.colony, hunted.host),
                vec![[0.0; 3], to],
            );
        }
    }
}
