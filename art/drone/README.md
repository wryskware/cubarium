# Colony AI drone

From the checkout root, set `RUN` to the output directory and `REFS` to the picked `drone-look-5-2026-12-09/turn2` directory. Use absolute paths. Run each stage after the preceding labd job succeeds.

```sh
lab quick --name drone-build --threads 2 --mem-gb 2 -- sh art/drone/rebuild.sh "$RUN"
/build/cubarium-tools/cargo-slot.sh cargo build --release --features rtx -p cubarium --example drone_capture
SLOT_VRAM_GB=2 /build/cubarium-tools/cargo-slot.sh cargo run --release --features rtx -p cubarium --example drone_capture -- "$RUN"
lab quick --name drone-sheet --threads 1 --mem-gb 1 -- python3 art/drone/compare.py "$RUN" "$REFS"
```

`model.py` sculpts the continuous curved screen and the skinned shell, fins and antennae. `build.py` writes `drone.glb`, reads its skin and animations back, and writes `rig/` plus measurements. The FRIG frame faces +x, +y up. The origin is at the shell centre so a hover controller can place it at any height. Arms fold aft in bind pose. L0–L4 use 16, 8, 4, 2 and 1 cells per world voxel.

The GLB eye primitive lifts off intact glass. For FRIG1, the builder prints those pixels onto the glass. `skin.json` supplies blue-eye and blank-screen tint rows, plus the named emitter colours that the capture applies to the fine palette. Full GLB gloss is view-dependent. FRIG1 carries RGB and skin weights, with emission supplied at palette load. The capture also accepts `--levels-only` after `RUN` to check the palette and measure the five levels on CPU.
