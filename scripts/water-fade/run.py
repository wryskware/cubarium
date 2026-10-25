#!/usr/bin/env python3
"""WATER-FADE-2: CPU snapshot prebuild, shared evidence, exclusive 4K base/tip/base timing.

run.py {prebuild|shared|timing} OUT BASE TIP SOURCE
No raw frame archive: motion streams to bounded scratch encodes, deleted after composition.
"""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

MAIN = Path('/home/wrysk/wryskware/cubarium')
SAVE = MAIN / 'runs/free-water-2026-10-23/world'
CONFIG = SAVE.parent / 'fw-config.toml'
FONT = '/usr/share/fonts/noto/NotoSans-Bold.ttf'
EXAMPLES = ('free_water_capture', 'water_fade_capture')
WATERS = ('weather-calm', 'weather-storm', 'today')
SIZES = ((1920, 1080), (3840, 2160))


def run(argv, *, cwd=None, env=None, log=None):
    print('+', ' '.join(map(str, argv)), flush=True)
    stream = open(log, 'w') if log else None
    try:
        subprocess.run(list(map(str, argv)), cwd=cwd, env=os.environ | (env or {}),
                       stdout=stream, stderr=subprocess.STDOUT if stream else None, check=True)
    finally:
        if stream:
            stream.close()


def git(source, *args):
    return subprocess.check_output(['git', '-C', str(source), *args])


def build_worker(out, source, tip, arm):
    """Only snapshot-tree mutations. Both renderers get identical capture fixture source."""
    tree = Path.cwd()
    fixture = 'crates/cubarium/examples/water_fade_capture.rs'
    (tree / fixture).write_bytes(git(source, 'show', f'{tip}:{fixture}'))
    manifest = tree / 'crates/cubarium/Cargo.toml'
    if 'name = "water_fade_capture"' not in manifest.read_text():
        with manifest.open('a') as stream:
            stream.write('\n[[example]]\nname = "water_fade_capture"\nrequired-features = ["rtx"]\n')
    fwc = tree / 'crates/cubarium/examples/free_water_capture.rs'
    fwc.write_text(fwc.read_text().replace('SimConfig::with_threads(8)', 'SimConfig::with_threads(4)'))
    run(['cargo', 'build', '-j', '4', '--release', '-p', 'cubarium', '--features', 'rtx',
         *sum((['--example', name] for name in EXAMPLES), [])], log=out / 'build.log')
    if arm == 'tip':
        log = out / 'test-build.jsonl'
        run(['cargo', 'test', '-j', '4', '--release', '-p', 'cubarium-gpu', '--lib', '--no-run', '--message-format=json'], log=log)
        paths = []
        for line in log.read_text().splitlines():
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if item.get('reason') == 'compiler-artifact' and item.get('executable') and item.get('profile', {}).get('test'):
                paths.append(Path(item['executable']))
        assert len(paths) == 1, paths
        tests = tree / 'target/release/water-fade-gpu-tests'
        shutil.copyfile(paths[0], tests)
        tests.chmod(0o755)
        run(['strip', '--strip-debug', tests])
    for name in EXAMPLES:
        run(['strip', '--strip-debug', tree / 'target/release/examples' / name])


def prebuild(out, base, tip, source):
    out.mkdir(parents=True, exist_ok=True)
    inputs = dict(base=base, tip=tip, fixture='64x12x36; 0.125m voxels; ellipse 0..45mm; capture override', files={})
    for path in (SAVE / 'world.bin', CONFIG, source / 'crates/cubarium/examples/water_fade_capture.rs'):
        inputs['files'][str(path)] = hashlib.sha256(path.read_bytes()).hexdigest()
    (out / 'inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
    for arm, commit in (('base', base), ('tip', tip)):
        dest = out / 'build' / arm
        dest.mkdir(parents=True, exist_ok=True)
        argv = ['python3', source / 'scripts/lab/labkit/snaprun.py', '--repo', source, '--commit', commit,
                '--slots', f'/build/labd/{out.name}-slots/{arm}', '--slot-count', '1',
                '--seed', source / 'target', '--out', dest]
        for name in EXAMPLES:
            argv += ['--artifact', f'{name}=release/examples/{name}']
        if arm == 'tip':
            argv += ['--artifact', 'gpu-tests=release/water-fade-gpu-tests']
        run([*argv, '--', 'python3', Path(__file__).resolve(), 'build-worker', dest, source, tip, arm])


def png_budget(size, count=1):
    # Conservative lossless RGBA PNG bound, including scanline filters and zlib chunks.
    return count * (size[0] * size[1] * 4 + size[1] + 65536)


def disk_budget(out, upcoming=0):
    # Snapshot targets and exported executables are the normal build cache. Every
    # evidence/scratch file counts, including temporary video encodes and raw PNGs.
    used = sum(p.stat().st_size for p in out.rglob('*')
               if p.is_file() and 'build' not in p.relative_to(out).parts)
    limit = 1024**3 - 8 * 1024**2  # Leave room for bounded logs and completion metadata.
    assert used + upcoming < limit, f'evidence/scratch budget: {used} current + {upcoming} upcoming exceeds {limit}'
    return used


def capture(out, source, arm, example, dest, args, env=None):
    dest.mkdir(parents=True, exist_ok=True)
    if example == 'free_water_capture':
        size = tuple(map(int, args[-2:]))
        reserve = png_budget(size, 0 if (env or {}).get('FWC_TIMING_ONLY') else 8)
    else:
        size = tuple(map(int, args[1:3]))
        reserve = png_budget(size) + png_budget((64, 90) if size[1] <= 90 else (1536, 1080))
        if len(args) > 3 and args[3] == 'motion':
            reserve += 202_000_000  # ffmpeg -fs 200M plus at most one packet/container tail.
    disk_budget(out, reserve + 2 * 1024**2)
    artifact = out / 'build' / ('tip' if arm == 'tip' else 'base') / 'artifact'
    tree = Path(json.loads((artifact / 'meta.json').read_text())['tree'])
    run(['timeout', '270', source / 'scripts/run-study.py', '--slot', '1', '--',
         artifact / example, dest, *args], cwd=tree, env=env, log=dest / 'run.log')


def helpers(source):
    spec = importlib.util.spec_from_file_location('water_v2_helpers', source / 'scripts/water-v2/run.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def diff_sheet(path, title, a, b, diff):
    """Two-times crops from the most changed 640x360 region; labels never cover imagery."""
    import numpy as np
    from PIL import Image, ImageDraw, ImageFont
    height, width = a.shape[:2]
    cw, ch = min(640, width), min(360, height)
    heat = diff.sum(axis=2, dtype=np.int64)
    integral = np.pad(heat.cumsum(0).cumsum(1), ((1, 0), (1, 0)))
    sums = integral[ch:, cw:] - integral[:-ch, cw:] - integral[ch:, :-cw] + integral[:-ch, :-cw]
    y, x = np.unravel_index(sums.argmax(), sums.shape)
    crops = [a[y:y + ch, x:x + cw], b[y:y + ch, x:x + cw],
             np.clip(diff[y:y + ch, x:x + cw] * 4, 0, 255).astype(np.uint8)]
    image = Image.new('RGB', (6 * cw, 160 + 2 * ch), (18, 18, 24))
    draw = ImageDraw.Draw(image)
    draw.text((24, 12), f'{title} | crop x={x} y={y}', font=ImageFont.truetype(FONT, 34), fill='white')
    for i, (label, crop) in enumerate(zip(('MAIN', 'TIP', 'DIFFERENCE x4'), crops)):
        draw.text((i * 2 * cw + 24, 85), label, font=ImageFont.truetype(FONT, 43), fill=(255, 230, 120))
        image.paste(Image.fromarray(crop).resize((2 * cw, 2 * ch), Image.Resampling.NEAREST), (i * 2 * cw, 160))
    image.save(path, compress_level=9)


def compare_natural(out, source, size, water):
    v2 = helpers(source)
    resolution = 'x'.join(map(str, size))
    sheets = out / 'sheets'
    lines = []
    for phase in ('p0', 'p1'):
        for view in ('whole', 'half', 'lake', 'low'):
            filename = f'{view}-{phase}-{water}.png'
            paths = {arm: out / 'natural' / arm / resolution / water / 'frames' / filename
                     for arm in ('base', 'tip', 'base2')}
            for right, label in (('tip', 'main/tip'), ('base2', 'main/main')):
                a, b = v2.load(paths['base']), v2.load(paths[right])
                diff, stats = v2.metrics(a, b)
                title = f'natural {resolution} {water} {view}-{phase} {label}'
                lines.append(f'{title}: {"DIFFER" if stats["pixels"] else "IDENTICAL"} pixels={stats["pixels"]} max={stats["max"]} mean={stats["mean"]:.6f} bbox={stats["bbox"]}')
                if stats['pixels'] and right == 'tip':
                    disk_budget(out, png_budget((3840, 880)))
                    diff_sheet(sheets / f'diff-{resolution}-{water}-{view}-{phase}.png', title, a, b, diff)
                paths[right].unlink()
            paths['base'].unlink()
    with (out / 'compare.txt').open('a') as report:
        report.write('\n'.join(lines) + '\n')
    disk_budget(out)


def compare_pond(out, source, size):
    from PIL import Image, ImageDraw, ImageFont
    v2 = helpers(source)
    resolution = 'x'.join(map(str, size))
    sheets = out / 'sheets'
    lines = []
    for view in ('free', 'fixed'):
        sheet = Image.new('RGB', (2560, 1600), (18, 18, 24))
        draw = ImageDraw.Draw(sheet)
        for row, weather in enumerate(('calm', 'storm')):
            paths = {}
            for col, arm in enumerate(('base', 'tip')):
                path = out / 'pond' / arm / resolution / weather / f'{view}.png'
                paths[arm] = path
                image = Image.open(path).convert('RGB')
                image.thumbnail((1280, 720), Image.Resampling.LANCZOS)
                x, y = col * 1280, row * 800
                draw.text((x + 24, y + 13), f'{"MAIN" if arm == "base" else "TIP"} | WEATHER {weather.upper()} | {view.upper()}',
                          font=ImageFont.truetype(FONT, 35), fill=(255, 230, 120))
                draw.text((x + 24, y + 53), 'Capture depth override: dry shore -> 45 mm pond',
                          font=ImageFont.truetype(FONT, 20), fill=(240, 240, 240))
                sheet.paste(image, (x + (1280 - image.width) // 2, y + 80))
            a, b = v2.load(paths['base']), v2.load(paths['tip'])
            diff, stats = v2.metrics(a, b)
            title = f'pond {resolution} {view} weather-{weather}'
            lines.append(f'{title}: {"DIFFER" if stats["pixels"] else "IDENTICAL"} pixels={stats["pixels"]} max={stats["max"]} mean={stats["mean"]:.6f} bbox={stats["bbox"]}')
            if stats['pixels']:
                disk_budget(out, png_budget((3840, 880)))
                diff_sheet(sheets / f'pond-diff-{resolution}-{view}-{weather}.png', title, a, b, diff)
            for path in paths.values():
                path.unlink()
        disk_budget(out, png_budget(sheet.size))
        sheet.save(sheets / f'{view}-{resolution}-main-tip-calm-storm.png', compress_level=9)
    with (out / 'compare.txt').open('a') as report:
        report.write('\n'.join(lines) + '\n')
    disk_budget(out)


def video(out, source):
    for arm in ('base', 'tip'):
        capture(out, source, arm, 'water_fade_capture', out / 'motion' / arm,
                ['calm', '960', '960', 'motion'])
    # Output is exactly 1920x1080: two 960x960 views under a readable 120px header.
    depth = r'%{eif\:45*sin(PI*t/19.9666667)\:d}'
    clock = r'%{pts\:hms}'
    graph = (f'[0:v][1:v]hstack=inputs=2,pad=1920:1080:0:120:color=0x121218,'
             f'drawtext=fontfile={FONT}:fontsize=36:fontcolor=0xffe678:x=24:y=10:text=MAIN | weather calm,'
             f'drawtext=fontfile={FONT}:fontsize=36:fontcolor=0xffe678:x=984:y=10:text=TIP | weather calm,'
             f'drawtext=fontfile={FONT}:fontsize=25:fontcolor=white:x=24:y=65:'
             f"text='Frame clock {clock} | capture depth max {depth} mm | filling then drying (0 - 45 - 0 mm)'[v]")
    disk_budget(out, 252_000_000)  # -fs 250M, plus the final packet/container tail.
    run(['ffmpeg', '-hide_banner', '-loglevel', 'error', '-y',
         '-i', out / 'motion/base/motion-scratch.mkv', '-i', out / 'motion/tip/motion-scratch.mkv',
         '-filter_complex', graph, '-map', '[v]', '-an', '-c:v', 'libx264', '-threads', '4',
         '-preset', 'medium', '-crf', '12', '-pix_fmt', 'yuv444p', '-fs', '250M', out / 'shallow-fill-dry.mp4'])
    metadata = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-of', 'json', out / 'shallow-fill-dry.mp4']))
    stream = metadata['streams'][0]
    assert (stream['width'], stream['height'], stream['pix_fmt']) == (1920, 1080, 'yuv444p'), stream
    assert 19.9 <= float(stream['duration']) <= 20.1, stream
    (out / 'video.json').write_text(json.dumps(metadata, indent=2) + '\n')
    for arm in ('base', 'tip'):
        (out / 'motion' / arm / 'motion-scratch.mkv').unlink()


def shared(out, base, tip, source):
    for arm in ('base', 'tip'):
        for weather in ('calm', 'storm', 'today'):
            capture(out, source, arm, 'water_fade_capture', out / 'smoke' / arm / weather, [weather, '160', '90'])
    artifact = out / 'build/tip/artifact'
    tree = Path(json.loads((artifact / 'meta.json').read_text())['tree'])
    run(['timeout', '270', artifact / 'gpu-tests', 'water_film_tests', '--nocapture', '--test-threads=1'], cwd=tree, log=out / 'water-film-tests.txt')
    fixed_results = (out / 'water-film-tests.txt').read_text()
    # --nocapture interleaves shader logs between a test's name and its "ok"; judge by the summary.
    assert 'defect_the_lit_tier_draws_a_surfaceless_film_as_bare_ground' in fixed_results, fixed_results
    assert '8 passed; 0 failed; 0 ignored' in fixed_results, fixed_results
    run(['timeout', '270', artifact / 'gpu-tests', '--exact',
         'wgpu_backend::render_core::core_tests::water::water_film_in_the_free_camera',
         '--nocapture', '--test-threads=1'], cwd=tree, log=out / 'free-water-film-test.txt')
    free_results = (out / 'free-water-film-test.txt').read_text()
    assert '1 passed; 0 failed; 0 ignored' in free_results, free_results
    (out / 'sheets').mkdir(exist_ok=True)
    (out / 'compare.txt').write_text('WATER-FADE-2 RGB comparisons; physical shallow-depth fixture is explicitly overridden.\n'
                                    'Main/main repeat rows measure process history noise; bbox is [left,top,right,bottom).\n')
    for png in (out / 'smoke').rglob('*.png'):
        png.unlink()
    for size in SIZES:
        resolution = 'x'.join(map(str, size))
        for water in WATERS:
            for arm in ('base', 'tip', 'base2'):
                capture(out, source, arm, 'free_water_capture', out / 'natural' / arm / resolution / water,
                        [CONFIG, SAVE, *map(str, size)], {'FWC_WATERS': water, 'FWC_SKIP_TIMING': '1'})
            # Compare one resolution/water unit, then immediately discard its raw panels.
            compare_natural(out, source, size, water)
        for arm in ('base', 'tip'):
            for weather in ('calm', 'storm'):
                capture(out, source, arm, 'water_fade_capture', out / 'pond' / arm / resolution / weather,
                        [weather, *map(str, size)])
        compare_pond(out, source, size)
    video(out, source)
    retained = disk_budget(out)
    (out / 'SHARED_DONE').write_text(f'Screenshots, GPU film tests, comparisons and 20s clip complete; retained {retained} bytes.\n')


def timing(out, base, tip, source):
    rows = [f'WATER-FADE-2 exclusive RTX 5090 4K timing: main {base}; tip {tip}',
            'Order base / tip / base. Per-pass medians of five after two; indicative between processes.',
            'Water and complete frame ms for all four original free_water_capture views.']
    for arm in ('base', 'tip', 'base2'):
        for water in WATERS:
            dest = out / 'timing' / arm / water
            capture(out, source, arm, 'free_water_capture', dest, [CONFIG, SAVE, '3840', '2160'],
                    {'FWC_WATERS': water, 'FWC_TIMING_ONLY': '1'})
            for line in (dest / 'times.txt').read_text().splitlines():
                if line.startswith('time ') and 'frame ' in line:
                    rows.append(f'{arm} {water}: {line}')
            (out / 'timings.txt').write_text('\n'.join(rows) + '\n')
    assert len(rows) == 39, f'expected 36 timing rows, got {len(rows) - 3}'
    for arm in ('base', 'tip'):
        shutil.rmtree(out / 'build' / arm / 'artifact')
    (out / 'DONE').write_text('WATER-FADE-2 shared evidence and exclusive timings complete.\n')
    if os.environ.get('LABD_OUT'):
        Path(os.environ['LABD_OUT'], 'DONE').write_text('WATER-FADE-2 complete.\n')


if __name__ == '__main__':
    mode = sys.argv[1]
    if mode == 'build-worker':
        build_worker(Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4], sys.argv[5])
    else:
        output, base, tip, repo = sys.argv[2:]
        out, source = Path(output), Path(repo)
        try:
            {'prebuild': prebuild, 'shared': shared, 'timing': timing}[mode](out, base, tip, source)
        except Exception:
            out.mkdir(parents=True, exist_ok=True)
            (out / 'FAILED').write_text(f'{mode} failed; read labd logs.\n')
            if os.environ.get('LABD_OUT'):
                Path(os.environ['LABD_OUT'], 'FAILED').write_text(f'{mode} failed.\n')
            raise
