//! WARM-KEY-FIX: what draws with a set of hardware sun pipelines takes it again when the set
//! changes. The mesh path's shade override (its shade and water passes, kept while the sun
//! stays: `MeshRtx::shade`) follows the set's contents (`RtxPipelines::serial`); the
//! structures' group follows the set's layout (`MeshRtx::set_pipelines`); the plants' group
//! follows their shade's layout (`Life::record`). The late-mode case itself is
//! `warm_key_independent_a_mode_compiled_later_marches_until_it_lands_then_traces`. Run with
//! `cargo nextest run -p cubarium-gpu --lib --features rtx -E 'test(warm_key_fix)'`.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::mesh_core::rtx::{MeshSun, RtxMode};

/// **A set's serial names its contents**: a copy keeps it, a set grown by a mode (or by
/// another's passes) gets a new one, and asking for a mode it has changes nothing; a set
/// compiled apart is another. Then **a set compiled apart, handed in while whole structures
/// stand, draws the same traced picture** with no validation error: its passes and layout
/// (a group made again for it) replace the old set's. Rejects a cached override that never
/// sees a grown set, and a group bound against another set's layout.
#[test]
fn warm_key_fix_a_set_changed_while_the_structures_stand_is_taken_again() {
    let scene = stoppers();
    let Some((rig, mut core)) = traced_rig(&scene) else { return };
    let (_, view) = &views()[1];
    let four = RtxMode { sun: MeshSun::Hardware, multisampled: true };
    let one = RtxMode { sun: MeshSun::Hardware, multisampled: false };
    let a = RtxPipelines::build_for(&rig.gpu, core.mesh_pipelines(), &[four]).expect("the 4x mode's pipelines");
    assert_eq!(a.clone().serial(), a.serial(), "a copy is the same contents");
    let same = a.with_modes(&rig.gpu, &[four]).expect("nothing to compile");
    assert_eq!(same.serial(), a.serial(), "asking for a mode the set has added nothing");
    let grown = a.with_modes(&rig.gpu, &[one]).expect("the 1x mode");
    assert_ne!(grown.serial(), a.serial(), "a set grown by a mode keeps its old serial");
    let mut absorbed = a.clone();
    absorbed.absorb(&grown);
    assert!(absorbed.has(one) && absorbed.serial() != a.serial(), "a set that took another's mode keeps its old serial");

    core.set_hardware_sun(&rig.gpu, a).unwrap();
    core.set_hardware_sun_first_build(0);
    let before = mesh_shot(&rig, &mut core, &scene, view, mesh(SunPath::Hardware));
    assert!(core.hardware_sun_drawn(), "the fixture: whole structures under the first set");
    let apart = RtxPipelines::build_for(&rig.gpu, core.mesh_pipelines(), &[four]).expect("the 4x mode compiled again");
    assert_ne!(apart.serial(), absorbed.serial(), "a set compiled apart shares a serial");
    core.set_hardware_sun(&rig.gpu, apart).unwrap();
    let after = mesh_shot(&rig, &mut core, &scene, view, mesh(SunPath::Hardware));
    assert!(core.hardware_sun_drawn(), "the set compiled apart did not trace");
    let d = differing(&after, &before);
    assert!(d <= 10, "the set compiled apart draws another picture: {d} pixels");
    rig.no_errors();
}
