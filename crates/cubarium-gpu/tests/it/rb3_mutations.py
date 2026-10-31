"""Throwaway production mutations, with an assertion failure (not a build error) as proof.
CPU keys run locally; rb3_gpu_mutations.rs runs GPU keys in the single lab job.
Source bytes are restored in finally, including failed/killed nested commands.
"""
from pathlib import Path
import os
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[4]
PREP = "crates/cubarium/src/sink/gpu/prepared.rs"
HOST = "crates/cubarium/src/sink/gpu/hosted.rs"
MESH = "crates/cubarium-gpu/src/wgpu_backend/mesh_core.rs"
VOLUME = "crates/cubarium-gpu/src/wgpu_backend/voxel.rs"
FREE = "crates/cubarium/src/sink/gpu/free_cam.rs"
CASES = {
    "absorb-classes": (PREP, "self.after_whole = after;", "self.after_whole = Vec::new();", "cubarium", "rb3_cpu_absorption", "absorbed whole kept older classes"),
    "dense-promotion": (PREP, "cubarium_gpu::voxel::bricks_go_whole(p.carried.bricks.len(), bricks, master.len())", "cubarium_gpu::voxel::bricks_go_whole(p.carried.bricks.len(), bricks, master.len()) && false", "cubarium", "rb3_cpu_density_promotion", "absorbed bricks past the exposed density threshold stayed incremental"),
    "seam-neighbour": (PREP, "Some((n, wrap_z)) if k == 0 || (k == 2 && wrap_z)", "Some((n, wrap_z)) if (k == 0 && n[0] == 0) || (k == 2 && wrap_z)", "cubarium", "rb3_cpu_touching", "a face or seam neighbour landed a frame later"),
    "dense-packet-mesh": ('crates/cubarium/src/sink/gpu/prepared.rs', 'if ctx.whole_asked > self.whole_done\n            && let Some(mesh) = &self.mesh', 'if (ctx.whole_asked > self.whole_done || carried.full)\n            && let Some(mesh) = &self.mesh', 'cubarium', 'rb3_cpu_dense', 'water: an unsolicited whole-world mesh was made'),
    "full-reload-mesh": (MESH, "let chunks = self.solid.reload(cells, None);\n        self.mesh_chunks(&chunks)", "let _chunks = self.solid.reload(cells, None);\n        self.whole().meshes", "cubarium-gpu", "rb3_cpu_full_reload_ignores", "remeshed unchanged classes"),
    "full-reload-neighbour": (MESH, "let chunks = self.solid.reload(cells, None);\n        self.mesh_chunks(&chunks)", "let chunks = self.solid.reload(cells, None);\n        self.mesh_chunks(&chunks[..chunks.len().min(1)])", "cubarium-gpu", "rb3_cpu_full_reload_meshes_exactly", "full reload at"),
    "staged-seam": (MESH, "written.push((i, slot, (m.glyph_cells, m.stop_cells)));", "self.slots[i] = slot; written.push((i, slot, (m.glyph_cells, m.stop_cells)));", "cubarium", "rb3_gpu_staged_seam", "staged seam became visible before all its members"),
    "early-flip": (VOLUME, "self.back_z = z1;", "self.back_z = z1;\n            encoder.copy_texture_to_texture(self.back.as_ref().unwrap().texture.as_image_copy(), self.world[0].texture.as_image_copy(), extent((w, h, dd)));", "cubarium", "rb3_gpu_volume", "a partial volume became visible"),
    "cpu-copy": (PREP, "std::mem::swap(front, &mut p.voxels);", "front.clone_from(&p.voxels);", "cubarium", "rb3_gpu_volume", "presenter copied the whole CPU volume"),
    "mesh-before-texels": (FREE, "let texels_in = self.renderer.waiting_carried().is_none();", "let texels_in = true;", "cubarium", "rb3_gpu_busy", "mesh installed ahead of its texels"),
    "paused-redraw": (HOST, "|| fine_fading || owed_work {", "|| fine_fading || (owed_work && false) {", "cubarium", "rb3_gpu_paused_host", "paused host stranded the staged mesh"),
    "whole-wake": (HOST, "self.lane.poke();", "self.lane.lock().poked = false;", "cubarium", "rb3_gpu_paused_whole", "whole request did not wake the idle pack lane"),
    "whole-recovery": (HOST, "side.whole_if_asked(&ctx)", "side.whole_if_asked(&PrepCtx { whole_asked: 0, ..ctx })", "cubarium", "rb3_gpu_paused_whole", "whole recovery waited for a new snapshot"),
    "frame-only-pick": (HOST, "self.pick_serial.load(Ordering::SeqCst) == serial", "slot.as_ref().is_some_and(|p| p.tag == 91) && serial > 0", "cubarium", "rb3_gpu_stand_reply", "old plant answer landed on another pick or world"),
    "pick-world": (HOST, "&& generation == side.generation", "&& generation > 0", "cubarium", "rb3_gpu_stand_reply", "old plant answer landed on another pick or world"),
}

def main():
    name = sys.argv[1]
    file, before, after, package, test, oracle = CASES[name]
    path = ROOT / file
    original = path.read_bytes()
    source = original.decode()
    assert source.count(before) == 1, (name, "mutation anchor must be unique")
    command = ["timeout", "250", "cargo", "nextest", "run", "-p", package,
               "--lib" if package == "cubarium" else "--test",
               *([] if package == "cubarium" else ["it"]),
               "-E", f"test(/{test}/)", "--no-tests=fail", "--failure-output", "immediate"]
    try:
        path.write_text(source.replace(before, after))
        result = subprocess.run(command, cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    finally:
        path.write_bytes(original)
    # The outer nextest still owns the original library executable path. Restore that
    # executable too before it starts another test; no baseline tests are rerun here.
    if os.environ.get("RB3_NESTED_MUTATION"):
        clean = subprocess.run(["timeout", "250", "cargo", "test", "-p", package, "--lib", "--no-run"],
                               cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        assert clean.returncode == 0, clean.stdout[-6000:]
    log = ROOT / "target" / "rb3-evidence" / f"{name}.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    log.write_text(result.stdout)
    assert result.returncode == 100 and oracle in result.stdout, (name, result.returncode, result.stdout[-6000:])
    print(f"KILLED {name}: {oracle}; restored {file}; log={log}", flush=True)

if __name__ == "__main__":
    main()
