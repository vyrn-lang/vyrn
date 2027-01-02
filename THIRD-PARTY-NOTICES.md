# Third-party notices

Vyrn itself is under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). This
file lists the third-party code committed to this repository, whose own notices
must travel with it. It is short on purpose.

## Björn Höhrmann's UTF-8 decoder DFA

`utf8d_table()` in `compiler/vyrn-codegen/src/lib.rs` reproduces the transition
table from "Flexible and Economical UTF-8 Decoder". The table is emitted into
every artifact `vyrn build` produces — `@__vyrn_utf8d` in the textual LLVM IR,
and the same bytes in a data segment in the direct wasm backend — so this
notice travels with those artifacts too.

    Copyright (c) 2008-2009 Bjoern Hoehrmann <bjoern@hoehrmann.de>
    See http://bjoern.hoehrmann.de/utf-8/decoder/dfa/ for details.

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

## The Khronos Vulkan header

`std/c/gpu_vk.h` holds the types and constants of
`vulkan_core.h` 1.3.275 that `gpu.c` uses, cut from the file and otherwise
unchanged. `vyrn` and a native binary that runs a kernel are compiled against it.

    Copyright 2015-2024 The Khronos Group Inc.
    SPDX-License-Identifier: Apache-2.0

The licence's text is [LICENSE-APACHE](LICENSE-APACHE).

## Catppuccin Icons

The strokes of all but four icons in `std/codekit/files.json` are those of
[Catppuccin Icons](https://github.com/catppuccin/vscode-icons), with each colour
replaced by the name of a role in a palette. The icons `config`, `lock`, `vyrn` and
`vyrn-component` are this repository's.

    MIT License

    Copyright (c) 2023 Catppuccin
    Copyright (c) 2023 thang-nm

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

## LangArena

Nine benchmark programs do the work of programs from
[LangArena](https://github.com/kostya/LangArena), and some are written from its
source: `brainfuck`, `calculator`, `graphsearch`, `huffman`, `jsoncoords`,
`lrucache`, `matmul`, `sorting` and `wordcount`, as `examples/*.vyrn` and under
`bench/harness/` in `c/`, `rust/` and `js/`.

    Copyright (c) 2026 'Konstantin Makarchev'

    MIT License

    Permission is hereby granted, free of charge, to any person obtaining
    a copy of this software and associated documentation files (the
    "Software"), to deal in the Software without restriction, including
    without limitation the rights to use, copy, modify, merge, publish,
    distribute, sublicense, and/or sell copies of the Software, and to
    permit persons to whom the Software is furnished to do so, subject to
    the following conditions:

    The above copyright notice and this permission notice shall be
    included in all copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
    EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
    MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
    NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
    LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
    OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
    WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Unicode CLDR

The files of `std/locales` are written by `scripts/locales.py` from the Unicode
Common Locale Data Repository, release 49. A program that formats a number, a price,
a date or a list with `std/i18n` holds the patterns and names of its own languages,
so this notice travels with it too.

    COPYRIGHT AND PERMISSION NOTICE

    Copyright © 2001–2026 Unicode, Inc.

    NOTICE TO USER: Carefully read the following legal agreement. BY
    DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
    SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
    TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
    DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

    Permission is hereby granted, free of charge, to any person obtaining a
    copy of data files and any associated documentation (the "Data Files") or
    software and any associated documentation (the "Software") to deal in the
    Data Files or Software without restriction, including without limitation
    the rights to use, copy, modify, merge, publish, distribute, and/or sell
    copies of the Data Files or Software, and to permit persons to whom the
    Data Files or Software are furnished to do so, provided that either (a)
    this copyright and permission notice appear with all copies of the Data
    Files or Software, or (b) this copyright and permission notice appear in
    associated Documentation.

    THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
    KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
    MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
    THIRD PARTY RIGHTS.

    IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
    BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
    OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
    WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
    ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
    FILES OR SOFTWARE.

    Except as contained in this notice, the name of a copyright holder shall
    not be used in advertising or otherwise to promote the sale, use or other
    dealings in these Data Files or Software without prior written
    authorization of the copyright holder.

## minimp3

The tables of `std/sound/mp3-frames`, and the order of the steps in its two
transforms, are those of [minimp3](https://github.com/lieff/minimp3).

    To the extent possible under law, the author(s) have dedicated all copyright
    and related and neighboring rights to this software to the public domain
    worldwide. This software is distributed without any warranty.
    See <http://creativecommons.org/publicdomain/zero/1.0/>.

## MIT KEMAR recordings of ears

`std/sound/ears.txt` is made from the head-related transfer functions of a KEMAR
dummy head, measured by Bill Gardner and Keith Martin at the MIT Media Lab. A
program that plays sounds at places carries them.

    This data is Copyright 1994 by the MIT Media Laboratory. It is provided free
    with no restrictions on use, provided the authors are cited when the data is
    used in any research or commercial application.

    Bill Gardner <billg@media.mit.edu>
    Keith Martin <kdm@media.mit.edu>

## The fox of examples/fox

`examples/fox/fox.glb` is the model Fox of Khronos' glTF sample assets
(https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/Fox),
unchanged. The model is by PixelMannen (CC0 1.0), its rigging and animation by
tomkranis (CC BY 4.0), and its conversion to glTF by @AsoboStudio and @scurest
(CC BY 4.0, https://creativecommons.org/licenses/by/4.0/legalcode). The release
archive does not hold it.

## Not third party, though the algorithm has a name

These are independent implementations written for this repository, from published
descriptions of algorithms their authors put in the public domain or a standard.
They are credited where they live and need no notice here: FNV-1a in
`std/hash.vyrn`, SplitMix64 in `std/random.vyrn` and `web/wasi-min.js`, and
SHA-256 in `compiler/vyrn-frontend/src/hash.rs`.

## Dependencies, which are not committed here

The Rust crates the compiler builds against are fetched by Cargo, not vendored,
so their sources carry their own notices. Every one is permissive:
`wasm-encoder` and `wasmtime` (Apache-2.0 WITH LLVM-exception, Bytecode
Alliance), `lsp-server`, `serde` and `serde_json` (MIT OR Apache-2.0),
`lsp-types`, `mimalloc` and `rustyline` (MIT). The VS Code extension bundles `vscode-languageclient` and its
transitive dependencies (MIT, Microsoft).

A native binary `vyrn build` produces also links the C library and compiler
builtins from whatever toolchain the user supplies — wasi-libc and compiler-rt
for `--target wasm`. Those come from the user's own sysroot, not from here.
