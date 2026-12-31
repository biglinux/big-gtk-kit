# GTK fixes held for upstream

Fixes to GTK itself, found while building the BigLinux desktop. They are kept
here until it is decided which to send upstream; none has been sent. Each has a
note with the cause, the change and how it was tested, with a patch where there
is one. The patches apply on the GTK release BigLinux ships, except selector-index,
which is for GTK main, and the test of label-focus-reference; each note says where
else its patch applies.

| fix | effect | state |
|---|---|---|
| [icon-cache-lookup](icon-cache-lookup.md) | a GTK 4 start with a large icon theme takes half the time (papient: 112 → 56 ms, 346 → 165 ms on an Intel HD 3000) | ready, test included |
| [image-missing-recursion](image-missing-recursion.md) | a missing icon with no `image-missing` in any theme falls back to GTK's own picture instead of overflowing the stack | ready, test included |
| [glyph-scaled-font-leak](glyph-scaled-font-leak.md) | GPU-rendered programs free the font of each frame of a scale animation (BigFiles' Connect to Server, 100 openings: 982 → 12 fonts, 17 MiB) | fixed on GTK main by 8c4460ce (the same change); the test is not there |
| [scale-animation-cache](scale-animation-cache.md) | the frames of a scale animation share cached glyphs, fills and strokes in GPU-rendered programs; text stays sharp at any scale (BigImages' About, 200 openings: 10 → 3 atlases, VRAM 55 → 27 MiB, measured before the fill and stroke cache keys gained the subpixel grid) | ready for 4.24, tests included; does not apply on main |
| [selector-index](selector-index.md) | a restyle and a new window find their CSS rules by name, id and class instead of trying every one (BigLinux shell: restyle 76.8 → 26.2 million instructions, a second Files window 434 → 310) | ready, on main; its note says how to bring it to 4.24 |
| [text-hinting-bounds](text-hinting-bounds.md) | a text that goes away takes its top and bottom row of pixels with it, with GTK's default hinting too (320 texts: 32 left a row → 0) | needs ten new reference pictures in GTK's tests; applies on 4.24 and main |
| [label-focus-reference](label-focus-reference.md) | a selectable label that takes the focus from a widget just removed no longer reads freed memory (BigSound's Help with criticals fatal: 2 of 2 runs stopped → 0 of 4) | ready, on main with its test; the change alone applies on 4.24 |
| [crossing-removed-target](crossing-removed-target.md) | a program no longer stops answering when a widget goes away as the keyboard or the pointer leaves it | finding only, no patch; our programs avoid it |
| [lost-frame](lost-frame.md) | a window whose frame the NVIDIA driver drops for lack of memory no longer stops for good | finding only, no patch; the kit brings the window back |
| [background-text-input](background-text-input.md) | accents typed in one window no longer land in a field of another window of the same program | finding only, no patch; the kit keeps the input in the window in use |
| [fonts-at-startup](fonts-at-startup.md) | where the font cost of a start goes; cuts for Pango and fontconfig | finding only, no patch |

`package/` builds Arch's `gtk4` 4.24.1 for testing (same split packages and file
lists as Arch's) with the patches above, except selector-index,
text-hinting-bounds and label-focus-reference. Its `.patch` links point at them.

```sh
cd package && makepkg -s
```

To compare with Arch's own `1:4.24.1-1`, build with the compiler flags it was
built with instead of the host's:

```sh
cd package && makepkg --config makepkg-arch-flags.conf -s
```

The patches are under GTK's license, LGPL-2.1-or-later. `package/` is derived
from Arch's packaging and is under its license, 0BSD.
