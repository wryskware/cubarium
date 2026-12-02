# Notices for the ported antialiasing filters (IMAGE-AA, 2026-12-01)

## Provenance

| File here | Taken from | Licence |
|---|---|---|
| `fxaa.wgsl` | Bevy `crates/bevy_anti_alias/src/fxaa/fxaa.wesl`, tag v0.20.1, https://github.com/bevyengine/bevy | MIT OR Apache-2.0 (Bevy); Bevy credits Timothy Lottes' NVIDIA FXAA 3.11 through kosua20/Rendu's `fxaa.frag` (MIT) and Fyrox's tweaks (MIT) |
| `smaa.wgsl` | Bevy `crates/bevy_anti_alias/src/smaa/smaa.wesl`, tag v0.20.1, itself a port of `SMAA.hlsl` from https://github.com/iryoku/smaa | MIT (SMAA notice below; Bevy's code MIT OR Apache-2.0) |
| `smaa_area.bin` | iryoku/smaa `Textures/AreaTex.h` (`areaTexBytes`, 160 x 560 RG8, 179,200 bytes), commit 71c806a838bdd7d517df19192a20f0c61b3ca29d | MIT (SMAA notice below) |
| `smaa_search.bin` | iryoku/smaa `Textures/SearchTex.h` (`searchTexBytes`, 64 x 16 R8, 1,024 bytes), same commit | MIT (SMAA notice below) |

The two tables are the header files' byte arrays written out unchanged, row by row as stored.

## SMAA

Copyright (C) 2013 Jorge Jimenez (jorge@iryoku.com)
Copyright (C) 2013 Jose I. Echevarria (joseignacioechevarria@gmail.com)
Copyright (C) 2013 Belen Masia (bmasia@unizar.es)
Copyright (C) 2013 Fernando Navarro (fernandn@microsoft.com)
Copyright (C) 2013 Diego Gutierrez (diegog@unizar.es)

Permission is hereby granted, free of charge, to any person obtaining a copy
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to
do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software. As clarification, there
is no requirement that the copyright notice and permission be included in
binary distributions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Bevy (MIT option)

MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
