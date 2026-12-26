# Changelog

## v0.2.8
- Add Long screenshot capture with sticky header/footer stripping, smooth 60 Hz scrolling, bottom-center Stop bar excluded from capture (`WDA_EXCLUDEFROMCAPTURE`), mixed-DPI fixes, and `32,000 px` / `384 MB` / `240`-frame safety caps
- Add configurable global Long screenshot hotkey and expanded clear (`×`) controls in Preferences -> Shortcuts
- Add click-to-preview full-resolution Shot set viewer with `Ctrl +/-`, cursor-anchored `Ctrl + Scroll`, `Ctrl + 0`, drag pan, double-click Fit/`1:1`, and `Esc`
- Preserve `1:1` HD Shot set sheets (`65,000 px` / `512 MB` guard) and auto-switch tall captures (`height > width * 1.8`) to Files (`CF_HDROP`) mode to keep full width in chat apps
- Route toolbar padding, gap, and side misclicks to the nearest button while blocking outer-halo `Close` triggers and consuming color-picker dismiss clicks
- Improve Windows `Win + V` compatibility (`PNG` before `CF_DIB`, `CanIncludeInClipboardHistory = 1`), fix `h_png` leak on `CF_DIB` allocation failure, and warn for `>4 MB` PNGs or `Files` mode

## v0.2.7
- Add General and Shortcuts tabs in Preferences with a configurable global Multi-screenshot hotkey (off by default)
- Add customizable Toolbar shortcuts for all 18 toolbar actions (empty by default except Copy Ctrl+C and Save Ctrl+S; Esc stays active as emergency close)
- Open Preferences automatically once on first launch after a fresh install
- Drive update toast and Preferences fade transitions with a DWM vsync ticker and cached toast surface
- Set WS_EX_LAYERED upfront on Preferences, flush Installing state before fade-out, and fix GDI+ test init order
- Clean up toolbar preview callout spacing and highlight repo link in social preview

## v0.2.6
- Reopen Preferences automatically after an in-app update completes
- Show the 5-second update success toast anchored over the Update button slot
- Check live UpdateLayeredWindow and timer animation during --selftest
- Add GitHub social preview image (1280x640)

## v0.2.5
- Make Instruction callouts larger by default (40px), higher contrast, and resizable
- Adjust Instruction size via toolbar -/+ stepper, mouse wheel, or Ctrl +/-
- Show animated update success toast (Updated from vX to vY) with close button and 5s auto-dismiss

## v0.2.4
- Show Instruction arrow-tip grab handles right after drawing (overlay-only)
- Skip creating an Instruction when clicking once without dragging an arrow
- Hide Full Changelog links in Preferences What's new and show concise notes
- Update README and screenshots for Shot set, Blur, Instruction, and Updates

## v0.2.3
- Multi-screenshot Shot set strip (A-Z) with Files (CF_HDROP) and One image copy/save
- Blur tool (irreversible outer-ring mosaic or solid fill) and Instruction numbered callouts
- Built-in GitHub updater in Preferences with progress bar and silent relaunch
- Double-click existing text annotations to edit in place; hover leave & clipboard fixes

## v0.2.2
- Auto-detect active `<prefix>_<number>` screenshot naming pattern in save folder
- Add toolbar preview generation to `--selftest`
