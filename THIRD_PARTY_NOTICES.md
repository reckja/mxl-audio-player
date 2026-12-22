# Third-party notices

Every third-party library that ends up in the image is listed here with its licence and version.
| Library | Version | Licence | Used for |
| --- | --- | --- | --- |
| mxl, mxl-sys (dmf-mxl/mxl, rev 218ddaa) | 0.1.0 | Apache-2.0 | MXL Rust bindings |
| libmxl (dmf-mxl/mxl, rev 218ddaa) | 1.1 | Apache-2.0 | MXL shared library, built into the image, loaded at run time |
| rtrb | 0.4 | MIT or Apache-2.0 | lock-free rings to the audio thread |
| hound | 3.5 | Apache-2.0 | WAV decoding |
| mxl-nmos (LeeO86/mxl-nmos) | 0.1.1 | MIT or Apache-2.0 | NMOS IS-04 and IS-05 node |
| tokio, axum, serde | see Cargo.lock | MIT | async runtime, HTTP server, serialisation |
| tower, http-body-util | see Cargo.lock | MIT | tests of the HTTP API (dev only) |
| opus (opusic-sys, bundles libopus) | see Cargo.lock | MIT / BSD-3-Clause | Opus encoder for the browser preview |
| MediaMTX (bluenviron) | v1.20.1, binary in the image | MIT | RTSP to WHEP for the preview (not linked, separate process) |
| symphonia | 0.5 | MPL-2.0 | Decoding FLAC, MP3, AAC (m4a) and Ogg Vorbis; used unmodified as a library. Note: AAC and MP3 are patent-encumbered formats in some countries; check what applies to you before you ship |
| ureq, rustls, rustls-pki-types, webpki-roots | 2.12, see Cargo.lock | MIT or Apache-2.0 (ureq, rustls, rustls-pki-types); CDLA-Permissive-2.0 (webpki-roots, root certificate data) | HTTP and HTTPS client of the stream player |
| pulldown-cmark | 0.13 | MIT | renders the built-in manual (`/manual`) from Markdown to HTML |
| pbkdf2 | 0.12 | MIT or Apache-2.0 | password hash of the own player pages |
| sha2, zip, tokio-util | see Cargo.lock | MIT or Apache-2.0 | SHA-256 of library files, ZIP packages, streaming files in HTTP responses |
| Lucide icons (lucide-static 1.91.0, https://lucide.dev) | 1.91.0 | ISC | the icons of the header buttons, copied as inline SVG into `web/index.html` (copyright Lucide Icons and Contributors; the licence text is below) |
| audio/ui design skill (https://github.com/ouestlabs/audio-ui) | main | MIT | colour values, token names and design rules of the «Modern» direction in `docs/DESIGN.md` and the CSS of `web/index.html` (values and principles only, no source code; copyright 2025 Ouest Labs) |
| tokio-tungstenite, futures-util | see Cargo.lock | MIT (tokio-tungstenite), MIT or Apache-2.0 (futures-util) | WebSocket client for Fader Start (NMOS IS-07) |
| tracing-subscriber | see Cargo.lock | MIT | log output |
| uuid, serde_json, libc, tracing | see Cargo.lock | MIT or Apache-2.0 | ids, JSON, system calls, logging |

Code adapted from `LeeO86/mxl-audio-mixer` (MIT, Copyright (c) 2026 Adrian Hilber): `src/mxlio/` (library loading, domain handling, flow writer) and `scripts/build-mxl.sh`.

Planned (not yet used, choose and record in step 1): an audio decoder (for example libsndfile, LGPL, dynamically linked, or pure-Rust decoders), libebur128 or a own implementation for LUFS (MIT).

Code from GPL projects (for example Audacity) must never be copied into this repository.

## Lucide (ISC License)

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
