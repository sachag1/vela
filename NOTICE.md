# Third-party notices

Vela is licensed under the GNU General Public License, version 3 (see
`LICENSE`). It includes or derives from the following work.

## gpui text input example

`app/src/text_input.rs` is adapted from `examples/input.rs` of gpui 0.2.2
(Zed Industries), licensed under the Apache License, Version 2.0 (a copy is in
`licenses/Apache-2.0.txt`).
Changes: a constructor, `set_text`, an inline-completion helper, a change
event, key bindings for Windows, and Vela's colours.

## liquid-glass-js

The refraction in `crates/vela-shell/src/glass.rs` is a Rust port of the
shader maths of liquid-glass-js (<https://github.com/dashersw/liquid-glass-js>),
Copyright (c) 2025 Armagan Amcalar, licensed under the MIT License (its text is
in `licenses/liquid-glass-js-MIT.txt`).

## Orbit

Vela is inspired by Orbit Browser by Emil (<https://github.com/emilnator/orbit>,
GPL-3.0). Its keyboard shortcuts, command bar behaviour, sidebar timings and
list of tracking parameters follow Orbit's. No Orbit source file is included.

## Rust libraries

The executable is built from 445 Rust libraries under permissive licences
(MIT, Apache-2.0, BSD, ISC, Zlib, Unicode and similar). They are listed, with
their licences and sources, in `THIRD-PARTY.md`.

It also links Microsoft's WebView2 loader, distributed with the WebView2 SDK
under Microsoft's licence for that SDK.

## Not bundled

- Microsoft Edge WebView2 Runtime, used at run time, is Microsoft's.
- uBlock Origin Lite (GPL-3.0) is downloaded by `tools/install_ublock.py` from
  <https://github.com/uBlockOrigin/uBOL-home> and is not part of this repository.
- CEF, used only by the prototype in `spikes/cef`, is downloaded at build time.

The icons in the interface are glyphs of the "Segoe Fluent Icons" font that
ships with Windows 11; the font is not redistributed.
