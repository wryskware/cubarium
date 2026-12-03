use super::{GroundCover, drawn_stand};
use crate::{Command, Flora, FloraConfig, Site, Species};
use cubarium_voxel::{Command as WorldCommand, Material, Topology, World, Wrap, fixture};

#[test]
fn torus_column_windows_match_a_whole_field_filter() {
    let wrap = Wrap::torus(5, 7);
    let mut field = GroundCover::default();
    for (x, y, z) in [(4, 2, 6), (0, 4, 0), (0, 1, 6), (0, 5, 3), (4, 4, 0), (0, 2, 0), (0, 3, 1)] {
        field.entry(Site { x, y, z });
    }

    for x in [0, 2, 4, wrap.width, u32::MAX] {
        for (lo, hi) in [(-1, 1), (5, 8), (-8, 9), (0, 0), (6, 6), (2, 1)] {
            let rows: Vec<_> = (lo..=hi).map(|z: i64| z.rem_euclid(i64::from(wrap.depth)) as u32).collect();
            let mut want: Vec<_> = field.cells().iter().map(|c| c.site)
                .filter(|s| s.x == x && rows.contains(&s.z)).collect();
            want.sort_unstable();

            // The index takes canonical, inclusive bounds. Split at the seam and put
            // the combined result back in site order, as the patrol scan does.
            let mut got = Vec::new();
            if lo <= hi {
                for run in wrap.z_interval(lo, hi).unwrap().runs().into_iter().filter(|run| !run.is_empty()) {
                    let sites: Vec<_> = field.column_window(x, run.start, run.end - 1).map(|c| c.site).collect();
                    assert!(sites.windows(2).all(|p| (p[0].z, p[0].y) < (p[1].z, p[1].y)));
                    got.extend(sites);
                }
            } else {
                got.extend(field.column_window(x, lo as u32, hi as u32).map(|c| c.site));
            }
            got.sort_unstable();
            assert_eq!(got, want, "column {x}, unwrapped rows {lo}..={hi}");
        }
        let mut want: Vec<_> = field.cells().iter().map(|c| c.site).filter(|s| s.x == x).collect();
        want.sort_unstable_by_key(|s| (s.z, s.y));
        assert_eq!(field.column_window(x, 0, u32::MAX).map(|c| c.site).collect::<Vec<_>>(), want);
    }
}

#[test]
fn field_stocks_with_fruit_knobs_never_hang_a_crop() {
    let mut world = World::empty(fixture::config(6, 8, 5, Topology::Ring));
    let mut config = FloraConfig::for_voxel_size(world.config().voxel_m);
    config.groundcover_field = true;
    let species = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];
    for sp in species {
        let sc = config.species_mut(sp);
        sc.fruit_cap = 1.0;
        sc.fruit_per_s = 1.0;
    }
    let mut flora = Flora::new(config);
    for (x, sp) in species.into_iter().enumerate() {
        let x = x as i64;
        world.apply(WorldCommand::SetMaterial { x, y: 1, z: 2, material: Material::Soil });
        let wood = flora.config().species(sp).wood_max;
        assert!(flora.apply(&world, Command::Seed { x, z: 2, species: sp, wood }));
    }
    for age in 0..=3 {
        flora.stagger_founder_crops(&world);
        let view = flora.view();
        assert_eq!(view.field.len(), species.len(), "fixture at age {age}");
        assert!(view.stands.is_empty(), "field founding must not create real stands");
        let sites: Vec<_> = view.field.cells().iter().map(|c| {
            assert_eq!(drawn_stand(view.config, c, &c.stocks[0]).fruit, 0.0);
            c.site
        }).collect();
        for site in sites {
            assert!(flora.take_stand_fruit(site, 1.0).is_none());
        }
        if age < 3 {
            flora.step(&mut world);
        }
    }
}
