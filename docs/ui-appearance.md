# Native menu presentation

The main menu, team selection, HQ, workshop and engine Options use the same
`legacy_ui` compositor. Game models and menu actions live in their existing
modules; `legacy_ui::State` contains only presentation bindings and interaction
state. Options has its own state so opening a modal cannot overwrite a workshop
document, selection, text draft or scroll position. Its hits replace underlying
hits until the modal closes.

## Shared controls

`legacy_ui::controls::Controls` instantiates button, checkbox, radio, dropdown and
slider prototypes from the installed GIB files. It retains native state artwork,
decorations and typography, assigns unique descendant names and accepts explicit
reference-pixel geometry. `label` uses the native font role. Existing GIB screens
already use these same widget kinds and renderer. Bind values, checks, choices
and actions through State and UiEvent; do not put game actions in the compositor.
Tree operations belong in `legacy_ui::widgets`, not in an editor-specific helper.

Original composition remains 800x600, proportionally scaled and centred. Pointer
coordinates use the inverse transform. Repeating backgrounds use native texture
dimensions instead of stretching a single metal tile across a panel.

## Fonts

Original GIFF files are read from the installed RA2.cfz, with their own atlas,
advances, bearings, baseline and line spacing. No original font or UI texture is
embedded in the binary. The renderer consumes a BitmapFont rather than a platform
font, preserving the original pixels. Text measurement, wrapping, caret movement
and painting resolve the same font. Ubuntu supplies characters absent from the
original atlas; ASCII glyphs remain unchanged.

Converted fonts, including supplementary glyphs, are cached at
`<game>/.ra2-rs/cache/fonts/<content-hash>.bin`. The key covers conversion version,
source GIFF and fallback font. Payloads have a checksum. Stale/corrupt caches are
rebuilt; a read-only installation still works without a disk cache. Increment
the conversion version in font.rs when changing the conversion algorithm.

## Alternative resource sets

Original is always available. Optional packs are discovered on startup at
`<game>/.ra2-rs/ui-themes/<directory>/theme.ron`:

```ron
(
    version: 1,
    id: "custom",
    images: {
        "common/metaldots_pattern.bmp": "textures/panel.png",
        "common/checkbox_checked.tga": "textures/check.png",
    },
    fonts: {
        "fg_mcn16": "fonts/body.ttf",
        "fg_dcn16": "fonts/button.ttf",
    },
)
```

Paths on the right are relative to the pack directory. Keys are the logical
resource names used in the original UI. Images accept PNG, BMP and TGA. Fonts
accept original GIFF or TTF/OTF supported by ab_glyph; outline fonts are rasterized
into the common font contract using the original role's line metrics. Omitted
resources fall back to Original, allowing gradual migration. A broken pack is
ignored without disabling other packs or the original UI.

`EngineSettings.ui_appearance` stores the chosen id; old preference files default
to `original`. When multiple packs are installed, Video Options exposes an
Interface dropdown. OK applies it at runtime, Cancel leaves the applied set
unchanged. Selection switches the asset resolver atomically and invalidates the
compositor cache, without rebuilding State or touching game state. Unknown saved
ids fall back to Original. Pack files are loaded once, not on every frame.

The same local settings file stores `multiplayer_name`. Nonempty edits to the
multiplayer player-name field are saved automatically and restored on startup.
Temporarily clearing the field preserves the last valid saved name. Older
settings files without this field use `Player`.

This supplies resource replacement, not a finished Pro mode. A future renderer
can support different resolution/scaling policies behind the same bindings.

## Shared interaction rules

Only the top modal receives input. Clicking its backdrop invokes its visible
Cancel action (or the equivalent No/Close/Resume action). Empty space inside
the modal consumes clicks, and dropdowns remain above that shield. Screens use
their existing cancellation handlers, so backdrop dismissal never applies drafts.

Native controls also include editable fields, panels and tables with individual
column widths and clipped labels. Exhibition and multiplayer share the same team
and robot picker. Decorated dropdown arrows share owner-based routing.

Input masks live in `legacy_ui::input_filter` and apply to typing, clipboard and
undo/redo. Room codes use eight digits grouped as `1234-5678`; full pasted
EndpointIDs remain supported. Connect is disabled until the target is valid.

The multiplayer browser presents LAN discovery, direct IP, room-code joining and
hosting as distinct actions. It displays only information the discovery protocol
actually supplies. The obsolete GameSpy artwork and browser flow are removed.

Workshop selection and placement share a contour/tint palette. Intersections
stay visible while the clearance map is active. Ctrl+A commits each accepted
placement immediately and keeps blue movement focus on it. Clicking elsewhere
or Escape only drops that focus; Ctrl+Z undoes the committed placement.

## Verification

`cargo test --offline --bin ra2-rs` tests settings commit/cancel and the resource
resolver. Set RA2_GAME_DIR to an installed game to additionally check native
control geometry, font-cache equivalence and dropdown regions. That test writes
reference renders to `logs/ui-reference/*.bmp` without copying game assets into
the source tree. `--workshop-check` exercises the existing GPU/input flow.
