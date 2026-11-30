//! TERRAIN-GROUPS-TESTS: independent CPU checks of the sample-group word `shade` keeps for the
//! terrain's extra passes (`mesh_shade.wgsl` msGroupWord, msListedGroups, msListedPixel and the
//! `msKeys` / extra-list writes in `shade`).
//!
//! Contract: a listed pixel's groups are the partition of its covered samples by the texel they
//! hit, in order of each group's first sample, its representative that first sample; sky
//! samples belong to no group. The word that carries them shares `msKeys[px].y` with the
//! texel key, the class (material, bands) and the sun bit, and at 8x the extra list's entry
//! with the pixel index: it must never touch their bits.
//!
//! Oracles: the partition worked here from each fixture's per-sample hits (never from the
//! shader's output), over every partition of 4 samples and every partition of 8 (21147 with the
//! sky, few enough to enumerate), plus arbitrary texel ids; the suffix counts from their own
//! recurrence; the bit fields read out of the WGSL source (the shifts and masks the code
//! writes), so a moved field fails here. The model follows the shader's integer steps (u32
//! shifts that drop high bits, the decode's `min`), with the shader's own rank table.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use super::SHADE;

const RCORE: &str = include_str!("../../../shaders/rcore.wgsl");
const WORLD: &str = include_str!("../../../shaders/world.wgsl");

/// The text after the first `needle` in `src`.
fn after<'a>(src: &'a str, needle: &str) -> &'a str {
    let at = src.find(needle).unwrap_or_else(|| panic!("the shader no longer has `{needle}`: recheck the group word's bits"));
    &src[at + needle.len()..]
}

/// The integer literal (decimal or 0x hex, a `u` suffix allowed) right after `needle`.
fn int_after(src: &str, needle: &str) -> u32 {
    let s = after(src, needle).trim_start();
    let (digits, radix) = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => (hex.chars().take_while(char::is_ascii_hexdigit).collect::<String>(), 16),
        None => (s.chars().take_while(char::is_ascii_digit).collect::<String>(), 10),
    };
    u32::from_str_radix(&digits, radix).unwrap_or_else(|e| panic!("no integer after `{needle}`: {e}"))
}

/// `MS_SUFFIX` as the shader declares it.
fn shader_suffix() -> [[u32; 8]; 8] {
    let mut rest = after(SHADE, "const MS_SUFFIX = array<array<u32, 8>, 8>(");
    let mut t = [[0u32; 8]; 8];
    for row in &mut t {
        rest = after(rest, "array<u32, 8>(");
        let body = &rest[..rest.find(')').expect("a row's end")];
        let vals: Vec<u32> = body.split(',').map(|v| v.trim().trim_end_matches('u').parse().expect("a count")).collect();
        assert_eq!(vals.len(), 8, "MS_SUFFIX row {body:?}");
        row.copy_from_slice(&vals);
    }
    t
}

/// F(r, k): the restricted-growth suffixes of length r after a prefix that used k labels
/// (the sky counted as label 0, always allowed): each old label keeps k, the new one makes
/// k + 1. Worked from the definition, not the shader's table.
fn suffixes(r: u32, k: u32) -> u64 {
    if r == 0 { 1 } else { u64::from(k) * suffixes(r - 1, k) + suffixes(r - 1, k + 1) }
}

/// The pixel's groups as the contract defines them: `hits[s]` is the texel sample `s` met
/// (`None`: the sky). Groups in order of their first sample.
#[derive(Debug, PartialEq, Eq)]
struct Expected {
    groups: Vec<Vec<usize>>,
    sky: Vec<usize>,
}

fn expected(hits: &[Option<u32>]) -> Expected {
    let mut groups: Vec<(u32, Vec<usize>)> = Vec::new();
    let mut sky = Vec::new();
    for (s, h) in hits.iter().enumerate() {
        match h {
            None => sky.push(s),
            Some(t) => match groups.iter_mut().find(|(id, _)| id == t) {
                Some((_, g)) => g.push(s),
                None => groups.push((*t, vec![s])),
            },
        }
    }
    Expected { groups: groups.into_iter().map(|(_, g)| g).collect(), sky }
}

/// What the extra passes recover (`msListedGroups`' saved-word path): per group its first
/// sample (the one it loads), its count, and each sample's group.
#[derive(Debug)]
struct Decoded {
    first: Vec<usize>,
    count: Vec<usize>,
    sample_of: Vec<i32>,
    sky: usize,
}

impl Decoded {
    fn groups(&self) -> Expected {
        let mut groups = vec![Vec::new(); self.first.len()];
        let mut sky = Vec::new();
        for (s, &i) in self.sample_of.iter().enumerate() {
            if i < 0 { sky.push(s) } else { groups[i as usize].push(s) }
        }
        Expected { groups, sky }
    }
}

/// The shader's fields, read from its source.
struct Layout {
    suffix: [[u32; 8]; 8],
    sun: u32,
    word: u32,
    /// 8x: the low bits in the key, the entry's shift for the rest, the entry's pixel mask.
    low_bits: u32,
    entry_shift: u32,
    pixel_mask: u32,
}

fn layout() -> Layout {
    let word = int_after(SHADE, "(word << ");
    assert_eq!(int_after(SHADE, "var word = main >> "), word, "the decode reads the word where shade writes it");
    let low_bits = int_after(after(SHADE, "word |= (entry >> "), ") << ");
    let entry_shift = int_after(SHADE, "word |= (entry >> ");
    assert_eq!(int_after(SHADE, "entry = pixel | ((word >> "), low_bits, "shade sends the bits the key cannot hold");
    assert_eq!(int_after(after(SHADE, "entry = pixel | ((word >> "), ") << "), entry_shift, "shade puts them where the decode reads them");
    assert!(SHADE.contains("select(3u, 7u, s == 3)"), "the 4x labels are no longer 2, 2, 2 and 3 bits wide");
    Layout {
        suffix: shader_suffix(),
        sun: int_after(SHADE, "msSunBit(RC_SUN) << "),
        word,
        low_bits,
        entry_shift,
        pixel_mask: int_after(SHADE, "let pixel = entry & "),
    }
}

/// `shade`: the group word for `hits`, then the key's y as `msKeys` stores it over `base`
/// (texel key and class, sun bit) and the list's entry for `pixel` (`(x, y)` at 4x).
fn encode(l: &Layout, hits: &[Option<u32>], base: u32, sun: u32, pixel: u32, xy: (u32, u32)) -> (u32, u32) {
    let n = hits.len();
    // msGroups' `sampleOf`: groups numbered by first occurrence, -1 the sky.
    let mut ids: Vec<u32> = Vec::new();
    let sample_of: Vec<i32> = hits
        .iter()
        .map(|h| match h {
            None => -1,
            Some(t) => match ids.iter().position(|i| i == t) {
                Some(i) => i as i32,
                None => {
                    ids.push(*t);
                    ids.len() as i32 - 1
                }
            },
        })
        .collect();
    let mut word = 0u32;
    if n == 4 {
        for s in 0..4 {
            word |= ((sample_of[s] + 1) as u32) << (2 * s);
        }
    } else if n == 8 {
        let mut k = 1u32;
        for s in 0..8 {
            let label = (sample_of[s] + 1) as u32;
            word += label * l.suffix[7 - s][(k - 1) as usize];
            k = k.max(label + 1);
        }
    }
    let main = base | (sun << l.sun) | (word << l.word);
    let entry = if n == 8 { pixel | ((word >> l.low_bits) << l.entry_shift) } else { xy.0 | (xy.1 << 16) };
    (main, entry)
}

/// `msListedGroups` on the saved word, and `msListedPixel`.
fn decode(l: &Layout, n: usize, main: u32, entry: u32) -> (Decoded, u32) {
    let mut word = main >> l.word;
    if n == 8 { word |= (entry >> l.entry_shift) << l.low_bits; }
    let mut d = Decoded { first: Vec::new(), count: Vec::new(), sample_of: vec![0; n], sky: 0 };
    for s in 0..n {
        let known = d.first.len() as u32;
        let label = if n == 8 {
            let block = l.suffix[7 - s][known as usize];
            let label = (word / block).min(known + 1);
            word -= label * block;
            label
        } else {
            (word >> (2 * s)) & if s == 3 { 7 } else { 3 }
        };
        let i = label as i32 - 1;
        d.sample_of[s] = i;
        if i < 0 {
            d.sky += 1;
            continue;
        }
        if i == known as i32 {
            d.first.push(s);
            d.count.push(0);
        }
        // A label past `known` would index past the groups (the shader's arrays): a defect.
        let slot = d.count.get_mut(i as usize).unwrap_or_else(|| panic!("label {label} with {known} groups at sample {s}"));
        *slot += 1;
    }
    let pixel = if n == 8 { entry & l.pixel_mask } else { entry };
    (d, pixel)
}

/// Every restricted-growth labelling of `n` samples with the sky (label 0 always allowed,
/// texel labels from 1 by first occurrence), as hits: every partition of the covered
/// samples, the sky anywhere.
fn all_labellings(n: usize) -> Vec<Vec<Option<u32>>> {
    fn go(prefix: &mut Vec<Option<u32>>, used: u32, n: usize, out: &mut Vec<Vec<Option<u32>>>) {
        if prefix.len() == n {
            out.push(prefix.clone());
            return;
        }
        for label in 0..=used + 1 {
            prefix.push(if label == 0 { None } else { Some(label - 1) });
            go(prefix, used.max(label), n, out);
            prefix.pop();
        }
    }
    let mut out = Vec::new();
    go(&mut Vec::new(), 0, n, &mut out);
    out
}

/// Listing needs two texels or more (`g.known > 1`): the only pixels whose word is read.
fn listed(hits: &[Option<u32>]) -> bool {
    expected(hits).groups.len() > 1
}

/// One fixture through encode and decode, every bit outside the word set (`base` the texel key
/// and class at their largest, the sun bit on) and the pixel index at its largest at 8x.
fn round_trip(l: &Layout, hits: &[Option<u32>], base: u32, pixel: u32) -> u32 {
    let (main, entry) = encode(l, hits, base, 1, pixel, (0xFFFF, 0xFFFF));
    let (d, back) = decode(l, hits.len(), main, entry);
    let want = expected(hits);
    assert_eq!(d.groups(), want, "hits {hits:?}: decoded {d:?}");
    assert_eq!(d.first, want.groups.iter().map(|g| g[0]).collect::<Vec<_>>(), "hits {hits:?}: a representative is not its group's first sample");
    assert_eq!(d.count, want.groups.iter().map(Vec::len).collect::<Vec<_>>(), "hits {hits:?}");
    assert_eq!(d.sky, want.sky.len(), "hits {hits:?}");
    let low = (1u32 << l.word) - 1;
    assert_eq!(main & low, base | (1 << l.sun), "hits {hits:?}: the word touched the key's other fields");
    if hits.len() == 8 {
        assert_eq!(back, pixel, "hits {hits:?}: the word touched the entry's pixel index");
    } else {
        assert_eq!(entry, 0xFFFF_FFFF, "hits {hits:?}: the 4x entry is no longer x | y << 16");
    }
    main >> l.word | if hits.len() == 8 { (entry >> l.entry_shift) << l.low_bits } else { 0 }
}

/// The bits the key's other fields use, from the code: the texel key (`KEY_TEXEL`; msKey's
/// k, du, dv and kind), the class (`matOf`'s material at 13, `Shade.bands` at 15) and the sun.
fn other_fields(l: &Layout) -> Vec<(&'static str, u32)> {
    let k_du = int_after(SHADE, "u32(f.k) | (u32(f.du) << ");
    let du_dv = int_after(SHADE, "(u32(f.du) << 3u) | (u32(f.dv) << ");
    let dv_kind = int_after(SHADE, "(u32(f.dv) << 7u) | (h.kind << ");
    let kinds = int_after(RCORE, "const KIND_TERRAIN = ") | int_after(RCORE, "const KIND_STAMPED = ");
    let key_texel = int_after(RCORE, "const KEY_TEXEL = ");
    assert_eq!(key_texel, (1 << (dv_kind + (32 - kinds.leading_zeros()))) - 1, "KEY_TEXEL no longer covers k, du, dv and kind exactly");
    assert!(k_du < du_dv && du_dv < dv_kind, "the texel fields moved");
    let mat_shift = int_after(SHADE, "(u32(matOf(v)) << ");
    let bands_shift = int_after(SHADE, "(sh.bands << ");
    let mat_mask = int_after(WORLD, "fn matOf(v: vec4<u32>) -> i32 { return i32(v.r & ");
    // Every edge band the terrain's shade can set (`rcSolidFace`: `s.bands |= N`).
    let bands = RCORE.match_indices("s.bands |= ").fold(0u32, |m, (i, _)| m | int_after(&RCORE[i..], "s.bands |= "));
    assert!(bands != 0, "no edge bands found");
    // msMainClass reads the class and the sun bit back where shade wrote them.
    assert_eq!(int_after(SHADE, "return ((key >> "), mat_shift, "msMainClass reads the class elsewhere");
    let class_bits = int_after(after(SHADE, "return ((key >> "), "u) & ");
    assert_eq!(class_bits, (mat_mask << mat_shift | bands << bands_shift) >> mat_shift, "msMainClass's class mask is not material and bands");
    assert_eq!(int_after(after(SHADE, "fn msMainClass"), "(((key >> "), l.sun, "msMainClass reads the sun bit elsewhere");
    vec![
        ("texel key", key_texel),
        ("material", mat_mask << mat_shift),
        ("bands", bands << bands_shift),
        ("sun", 1 << l.sun),
    ]
}

/// **Every partition of a pixel's samples, the sky in any place, comes back from the saved
/// word as the groups by texel hit, each represented by its first sample.** All 4-sample and
/// all 8-sample labellings (every set partition of the covered samples, the sky anywhere,
/// sample 0 included), every key bit outside the word set and, at 8x, the largest pixel index
/// a 2^28 entry can hold. Rejects a rank table off by one entry, a decode without its `min`
/// (a new label read as a larger one), a 4x field one bit short for sample 3, a word written
/// over the sun or class bits, and an 8x entry whose high rank bits spill into the pixel.
#[test]
fn every_partition_of_4_and_8_samples_survives_the_group_word() {
    let l = layout();
    let base = other_fields(&l).iter().filter(|(n, _)| *n != "sun").fold(0, |m, (_, b)| m | b);
    // 1 sample: one texel or the sky, never listed, no membership bits.
    for hits in all_labellings(1) {
        assert!(!listed(&hits), "1x: {hits:?} listed");
        assert_eq!(encode(&l, &hits, base, 1, 0, (0, 0)).0 >> l.word, 0, "1x: {hits:?} sets membership bits");
    }
    for n in [4usize, 8] {
        let all = all_labellings(n);
        let total: u64 = suffixes(n as u32, 1);
        assert_eq!(all.len() as u64, total, "{n}x: the enumeration is not every labelling");
        let mut words = BTreeSet::new();
        for hits in all.iter().filter(|h| listed(h)) {
            let word = round_trip(&l, hits, base, l.pixel_mask);
            assert!(words.insert(word), "{n}x: two partitions share word {word} (last {hits:?})");
            if n == 8 {
                assert!(u64::from(word) < total, "8x: rank {word} past the {total} labellings");
            }
        }
        eprintln!("{n}x: {} listed partitions round-trip, {} labellings in all", words.len(), all.len());
    }
}

/// **The partition does not depend on which texels the samples met, only on which samples
/// share one.** Named fixtures (all one texel but one sky sample; eight distinct texels at
/// 8x; sky at sample 0 so the first group starts later; sky in every position; two groups of
/// equal size, the tie `msBest` breaks by first occurrence) and arbitrary texel ids from a
/// fixed LCG, so the first-occurrence numbering is not the identity. Rejects an encode keyed
/// on the texel's own number or on the group's size order.
#[test]
fn named_and_arbitrary_texel_fixtures_round_trip() {
    let l = layout();
    let t = |v: &[i32]| v.iter().map(|&x| (x >= 0).then(|| x as u32 * 977 + 13)).collect::<Vec<_>>();
    let named: [(&str, Vec<Option<u32>>); 8] = [
        ("8 distinct texels", t(&[7, 6, 5, 4, 3, 2, 1, 0])),
        ("sample 0 sky, the first group from sample 1", t(&[-1, 3, 3, 9, 9, 9, -1, 3])),
        ("sky at the last sample", t(&[2, 1, 2, 1, 2, 1, 2, -1])),
        ("sky between, groups tied 3-3", t(&[5, -1, 6, 5, -1, 6, 6, 5])),
        ("six sky, two texels", t(&[-1, -1, 4, -1, -1, 8, -1, -1])),
        ("4x: sample 0 sky, the rest three texels", t(&[-1, 1, 2, 3])),
        ("4x: tie 2-2 interleaved", t(&[9, 4, 9, 4])),
        ("4x: four distinct", t(&[3, 2, 1, 0])),
    ];
    for (what, hits) in &named {
        assert!(listed(hits), "{what}: fixture not listed");
        round_trip(&l, hits, 0, 0);
        eprintln!("{what}: ok");
    }
    let mut seed = 0x7E44_A1Bu32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 8
    };
    for trial in 0..20_000 {
        let n = if trial % 2 == 0 { 4 } else { 8 };
        let span = 1 + next() % 9;
        let hits: Vec<Option<u32>> = (0..n).map(|_| { let v = next() % (span + 1); (v > 0).then(|| v * 0x9E37 + trial) }).collect();
        if listed(&hits) {
            round_trip(&l, &hits, 0, next() & l.pixel_mask);
        }
    }
}

/// **The membership bits are spare: they overlap no other field of the key word, at their
/// largest, nor of the 8x list entry; and the shader's rank table is the suffix count.** The
/// fields as the code writes them (texel key: k, du, dv, kind under `KEY_TEXEL`; material
/// `matOf` & 3 at 13; every edge band `rcSolidFace` sets, at 15; the sun bit; the word at
/// its shift, 9 bits at 4x and 11 at 8x; the entry's 28-bit pixel and 4 rank bits). Rejects
/// a field moved onto another, a band added past five bits, a 4x word one bit wider, and a
/// rank table entry that is not F(r, k).
#[test]
fn the_group_word_overlaps_no_other_field_and_its_table_is_the_suffix_count() {
    let l = layout();
    for r in 0..8u32 {
        for k in 1..=8u32 {
            // Sample 7 - r is reached with at most 8 - r labels (the sky and 7 - r texels).
            if k <= 8 - r {
                let want = suffixes(r, k);
                assert_eq!(u64::from(l.suffix[r as usize][(k - 1) as usize]), want, "MS_SUFFIX[{r}][{}] is not F({r}, {k})", k - 1);
            }
        }
    }
    let ranks = suffixes(8, 1);
    assert!(ranks <= 1 << (l.low_bits + (32 - l.entry_shift)), "{ranks} ranks do not fit {} + {} bits", l.low_bits, 32 - l.entry_shift);
    assert!(l.word + l.low_bits <= 32, "the key's top {} bits cannot hold the word's low {} bits", 32 - l.word, l.low_bits);
    // The 4x word's widest value: labels 1, 2, 3, 4 at fields of 2, 2, 2, 3 bits.
    let wide4 = all_labellings(4).iter().map(|h| encode(&l, h, 0, 0, 0, (0, 0)).0 >> l.word).max().unwrap();
    assert!(wide4 < 1 << (32 - l.word), "the 4x word {wide4} loses bits in the key");
    let mut fields = other_fields(&l);
    fields.push(("group word (8x low part; holds 4x's)", u32::MAX << l.word));
    for (i, (a, ma)) in fields.iter().enumerate() {
        for (b, mb) in &fields[i + 1..] {
            assert_eq!(ma & mb, 0, "{a} ({ma:#010x}) and {b} ({mb:#010x}) share bits");
        }
    }
    assert_eq!(l.pixel_mask & (u32::MAX << l.entry_shift), 0, "the 8x entry's pixel and rank bits overlap");
    assert_eq!(l.pixel_mask, (1 << l.entry_shift) - 1, "the 8x entry's pixel mask is not every bit below the rank");
}

/// **Only 1, 4 and 8 samples reach the shade.** The word has encodings for 4 and 8 alone (at 1
/// a pixel can never list: one sample meets one texel); any other count would decode its
/// listed pixels as sky. The check that makes the other counts unreachable is the mesh
/// primary's (`check_samples`), on an adapter that offers every count.
#[test]
fn only_the_sample_counts_the_word_encodes_pass_the_mesh_check() {
    for n in 0..=64u32 {
        let ok = super::check_samples(n, |_, _| true).is_ok();
        assert_eq!(ok, matches!(n, 1 | 4 | 8), "{n} samples: check gives {ok}");
    }
}
