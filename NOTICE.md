# Third-party notices

Vela is licensed under the GNU General Public License, version 3 (see
`LICENSE`). It includes or derives from the following work.

## gpui text input example

`app/src/text_input.rs` is adapted from `examples/input.rs` of gpui 0.2.2
(Zed Industries), licensed under the Apache License, Version 2.0 (a copy is in
`licenses/Apache-2.0.txt`).
Changes: a constructor, `set_text`, an inline-completion helper, a change
event, key bindings for Windows, and Vela's colours.

## gpui

`vendor/gpui` is a modified copy of gpui 0.2.2 (<https://github.com/zed-industries/zed>,
Zed Industries), licensed under the Apache License, Version 2.0 (a copy is in
`vendor/gpui/LICENSE-APACHE`).
Changes: right-to-left text (Hebrew, Arabic) is drawn in its reading direction on
Windows, carets and clicks follow it, and so does the "…" of a cut line (`src/platform/windows/direct_write.rs`,
`src/text_system/line_layout.rs`, `src/text_system/line_wrapper.rs`; the other `ShapedRun` constructors are adapted).
The examples and integration tests are left out.

## liquid-glass-js

The refraction in `crates/vela-shell/src/glass.rs` is a Rust port of the
shader maths of liquid-glass-js (<https://github.com/dashersw/liquid-glass-js>),
Copyright (c) 2025 Armagan Amcalar, licensed under the MIT License (its text is
in `licenses/liquid-glass-js-MIT.txt`).

## Geist

The interface is set in Geist (<https://github.com/vercel/geist-font>),
Copyright (c) Vercel, in collaboration with basement.studio, licensed under the
SIL Open Font License 1.1 (its text is in `licenses/Geist-OFL.txt`). Three
weights are embedded in the executable, unmodified.

## Orbit

Vela is inspired by Orbit Browser by Emil (<https://github.com/emilnator/orbit>,
GPL-3.0). Its keyboard shortcuts, command bar behaviour, sidebar timings and
list of tracking parameters follow Orbit's. No Orbit source file is included.

## Rust libraries

The executable is built from 456 Rust libraries under permissive licences
(MIT, Apache-2.0, BSD, ISC, Zlib, Unicode and similar). They are listed, with
their licences and sources, in `THIRD-PARTY.md`.

It also links Microsoft's WebView2 loader, distributed with the WebView2 SDK
under Microsoft's licence for that SDK.

## Not bundled

- Microsoft Edge WebView2 Runtime, used at run time, is Microsoft's.
- uBlock Origin Lite (GPL-3.0) is downloaded by Vela, at the user's request,
  from <https://github.com/uBlockOrigin/uBOL-home>. It is not part of this
  repository or of the executable.
- CEF, used only by the prototype in `spikes/cef`, is downloaded at build time.

The icons in the interface are glyphs of the "Segoe Fluent Icons" font that
ships with Windows 11; the font is not redistributed.
