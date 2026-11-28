# Third-party notices

Vela is licensed under the GNU General Public License, version 3 (see
`LICENSE`). It includes or derives from the following work.

## gpui text input example

`app/src/text_input.rs` is adapted from `examples/input.rs` of gpui 0.2.2
(Zed Industries), licensed under the Apache License, Version 2.0:
<https://github.com/zed-industries/zed/blob/main/crates/gpui/LICENSE-APACHE>.
Changes: a constructor, `set_text`, an inline-completion helper, a change
event, key bindings for Windows, and Vela's colours.

## liquid-glass-js

The refraction in `crates/vela-shell/src/glass.rs` is a Rust port of the
shader maths of liquid-glass-js by dashersw, licensed under the MIT License:
<https://github.com/dashersw/liquid-glass-js>.

## Orbit

Vela is inspired by Orbit Browser by Emil (<https://github.com/emilnator/orbit>,
GPL-3.0). Its keyboard shortcuts, command bar behaviour, sidebar timings and
list of tracking parameters follow Orbit's. No Orbit source file is included.

## Not bundled

- Microsoft Edge WebView2 Runtime, used at run time, is Microsoft's.
- uBlock Origin Lite (GPL-3.0) is downloaded by `tools/install_ublock.py` from
  <https://github.com/uBlockOrigin/uBOL-home> and is not part of this repository.
- CEF, used only by the prototype in `spikes/cef`, is downloaded at build time.

The icons in the interface are glyphs of the "Segoe Fluent Icons" font that
ships with Windows 11; the font is not redistributed.
