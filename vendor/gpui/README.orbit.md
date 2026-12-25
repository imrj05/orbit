# Orbit’s GPUI 0.3.0 patches (#219)

The workspace patches three crates.io packages: `gpui`, `gpui_platform_apple`
and `gpui_platform_windows`. Start a refresh from the published sources of all
three, then replay the changes below. Paths are relative to each crate under
`vendor/`. The manifests are unchanged; the old 0.2.2 Clippy and `taffy.rs`
workarounds are gone. Orbit omits the core crate’s `examples/` and Cargo’s
registry-local `.cargo-ok` files.

**No Linux patch.** For hide-to-tray (#131), `crates/orbit-pi/src/tray.rs`
uses upstream `App::set_quit_mode`: `QuitMode::Explicit` while the tray icon
is available, `QuitMode::LastWindowClosed` otherwise. Do not replay the old
X11 and Wayland event-loop changes.

## `gpui` — shared code

### Frosted glass: replay together with the Apple renderer

- `src/scene.rs`: `backdrop_blur_marker(sigma)` and
  `backdrop_blur_fade_marker(sigma)` encode a blur radius in a transparent
  border colour. Export the decoding and sample-bounds helpers for the separate
  renderer crate. Isolate glass quads within shared layers and reserve the
  entire sampled region (including `ceil(3σ) + 2` pixels of bleed) when ordering
  primitives. Otherwise batching can move content across a backdrop read.
- `src/style.rs`: pass the marker to the fill quad, even for a transparent or
  absent fill, and suppress the separate border. Draw visible hairlines as an
  overlay instead.
- `src/window.rs`: scale the marker’s sigma from logical points to device
  pixels in `paint_quad`.

### Borders

- `src/window.rs`: `snap_border_widths` keeps a border's fractional device
  pixel value instead of rounding it and clamping every non-zero stroke up to
  one device pixel. Both quad shaders already antialias the inner edge
  (`saturate(antialias_threshold - inner_sdf)` in
  `gpui_platform_apple/src/shaders.metal` and the same SDF in
  `gpui_renderer_d3d11`'s `shaders.hlsl`), so a sub-pixel width paints as
  partial coverage. Layout is deliberately untouched: `src/taffy.rs` still snaps
  stroke widths, so element geometry stays on whole device pixels and only the
  painted ring goes sub-pixel. Without this patch `FrameExt::frame_half`'s
  0.2pt frame renders the same as 0.5pt on a 2x display. Check by comparing a
  0.2pt frame with `px(0.5)` on a Retina display: the thinner one is fainter and
  softer-edged, and no edge drops out at fractional positions.

### Text

- `src/text_system.rs`, `src/text_system/line_layout.rs`: replace the scalar
  `force_width` in `shape_line` and `layout_line` with
  `force_widths: Option<&[Pixels]>`. Include the advances in the layout cache
  key. Orbit’s terminal supplies one advance per character: a wide character
  owns two cells, a combining mark anchors to the preceding cell, and glyphs
  in a cluster share a column. `None` preserves natural shaping. Replay the
  updated layout tests too.
- `src/text_system/line.rs`, `src/elements/text.rs`: add `TextBackgroundChip`,
  `WrappedLine::paint_background_with_chips` and `StyledText::with_background_chips`
  for inline code (#168). Round and pad only matching background colours at
  paint time. Other runs keep rectangular backgrounds; glyphs do not move.

### Images

- `src/assets.rs`: `RenderImage::render_size` is public. An SVG's bitmap is
  larger than the image, and Orbit lays images out before they paint.

### Scrolling

- `src/elements/div.rs`: `shift_wheel_to_horizontal()` lets nested scrollers
  use the native X delta or fall back to Y. Consume Shift+wheel only when the
  clamped horizontal offset actually changes.
- `src/elements/list.rs`: apply each wheel delta once to the live scroll
  anchor and viewport, not accumulated deltas against a captured position.
  Clamp the bottom-aligned tail sentinel before applying the first notch,
  skip empty viewports and bound the reported visible range by the item count.

### Visual tests

- `src/app/test_context.rs` and `src/window.rs`: finish deferred draws inside
  `VisualTestContext::draw` before its arena is cleared. Otherwise the refresh
  dereferences stale popover elements.

### Hover groups

- `src/elements/div.rs`: make `Interactivity::group` and
  `Interactivity::group_hover_style` public. `orbit-pi`'s `motion/group.rs`
  reads a control's group name and replaces a child's one-frame group style
  with the control's own fade. No behaviour changes in GPUI itself.

### Accessibility

Orbit names its controls (`crates/orbit-pi/src/ui/a11y.rs`); these patches make
the tree complete without a role or label at every call site.

- `src/window.rs`, `src/window/a11y.rs`: `Window::report_text_to_a11y` (public,
  for custom text elements) adds painted text as a `Label`. Text inside a
  `Label` is skipped; inside a `Heading` it becomes the heading's name.
  `transact` rewinds nodes when a prepaint is retried, or they appear twice.
- `src/elements/text.rs`: text elements report themselves.
- `src/elements/div.rs`, `src/element.rs`: a keyed element with a click
  listener, or a pointing-hand cursor and a mouse press listener, is a `Button`
  unless it says otherwise (`Element::a11y_role_is_implied`). An implied button
  that holds other controls becomes a `Group`, because a screen reader treats a
  button as one stop. Control roles that act on mouse down or up advertise
  `Click`.
- `src/window/a11y/debug.rs`: the JSON dump includes `disabled`, `modal` and
  `live`.
- `src/app/test_context.rs`, `src/platform/test/window.rs`:
  `simulate_accessibility_action`.

### Windows linking

- `build.rs`: skip GPUI’s Windows resource embedding. `gpui_platform` enables
  `windows-manifest` unconditionally, but Orbit embeds its own `RT_MANIFEST`.
  Linking both causes `CVT1100`.

## `gpui_platform_apple` — Metal backdrop pass

- `src/metal_renderer.rs`: allow reads from the drawable even in release
  builds. Split rendering at marked quads, including the reverse opaque pass,
  so each blur samples only earlier content. Composite before drawing the
  marked quad’s tint.
- `src/metal_renderer/backdrop.rs` **(new file)**: capture the expanded region,
  run `MPSImageGaussianBlur` at full resolution with clamped edges and pass
  the sharp and blurred textures to the composite. Cache kernels and scratch
  textures; a glass-free frame more than two seconds after last use clears both.
- `src/shaders.metal`: keep the composite parameter layout in sync with
  `backdrop.rs`. Preserve sharp pixels outside the rounded bounds. For the
  fade marker, transition from clear at the top to frosted at the bottom over
  the original bounds, so clipping does not restart the fade.

## `gpui_platform_windows` — IME composition

- `src/events.rs`: call `unmark_text` on both `WM_IME_ENDCOMPOSITION` and
  `WM_INPUTLANGCHANGE`. Return `None` for the former so `DefWindowProc` still
  runs. An empty preedit need not end a composition (#100), but switching
  languages must release Backspace and shortcuts from the old IME (#206).

## Checking a refresh

Compare each tree with its matching `~/.cargo/registry/src/*/<crate>-0.3.0`
source (adjust the version on upgrade). Include newly added files, not just
changes to existing files. Run the app tests with `glass`, `background_chip`,
`inline_code_chip`, `shift_wheel` and `a11y` as separate filters.

On macOS Metal, check that glass blurs both wallpaper and overlapping content;
other renderers should retain plain translucent fills. On Windows, check the
app links and shortcuts work after switching input languages mid-composition.
On Linux, close the last window with and without a working tray icon.
