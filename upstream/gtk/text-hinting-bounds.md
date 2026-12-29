# GskTextNode: hinted text leaves a row of ink outside its bounds

When a text goes away or changes, a faint line of dots can stay above or below
it until something else redraws the place: in BigFiles' storage page, the dots of
the "ê" and "í" of the text that was there before. It can happen in every GTK 4
program unless the desktop turns hinting off: `gtk-font-rendering` set to
automatic, the default, asks for slight hinting (`gtk_widget_update_pango_context()`).
Manual rendering with `gtk-hint-font-metrics` on, as the BigLinux desktop sets,
changes which texts leave a mark, not that they do: of ten labels in Noto Sans Nerd
Font, 10 to 18 points, erased one at a time, three leave one; none does with
`gtk-xft-hintstyle` at `hintnone`.

`gsk_text_node_new2()` (`gsk/gsktextnode.c`) takes the bounds of the node from
`gsk_get_glyph_string_extents()` (`gsk/gskprivate.c`), which measures the font
without hinting. The ink is drawn hinted:

- hinting moves the outlines to the pixel grid vertically;
- the renderers place a hinted glyph on a whole pixel vertically
  (`gsk_gpu_node_processor_add_glyph_node()`, `align_scale_y = scale`; cairo
  does the same), up to half a pixel from where the bounds were measured.

So the ink can reach one device pixel above or below the bounds. The bounds decide
what is redrawn when the node goes, and that row is left out.

`text-hinting-bounds.patch` (2 files, +87) applies on 4.24.2 and on main
5507fb5481.

## Change

The bounds of a node whose font is hinted grow by one pixel above and below. At
scale 1 and more that covers the device pixel the ink can reach; under a scale
below 1 one device pixel is more than that, and a row can still be left out.
Fonts without hinting keep the bounds they had.

## Measurement

Five texts in Noto Sans at eight sizes (9 to 24 points) and eight vertical
positions within a pixel, 320 texts for each line, drawn by the GL renderer on an
NVIDIA GTX 1660 Ti. Counted: texts with ink outside the pixels their bounds touch.

| hinting | scale | 4.24.2 | patched |
|---|---|---|---|
| slight | 1 | 32 | 0 |
| slight | 1.25 | 17 | 0 |
| slight | 2 | 12 | 0 |
| medium, full | 1 | 46 | 0 |
| medium, full | 1.25 | 16 | 0 |
| medium, full | 2 | 4 | 0 |
| none | 1, 1.25, 2 | 0 | 0 |

The ink left out is one row, never a column, as dark as 128/255 at scale 1 and
255/255 at scale 2. The cairo renderer leaves 20, 12 and 12 texts with slight
hinting, and none with the patch.

## GTK's own tests

`/rendernode/text/hinted-bounds` in `testsuite/gsk/misc.c` fails without the change
and passes with it. `gsk-gl`, `gsk-cairo` and `gsk-serialize` have 5,667 tests.

- 118 of them stop matching. The comparison takes its frame from the node's bounds,
  so a file whose outermost node is a text gets a taller picture than its reference:
  `big-box-glyph`, `glyph-antialias`, `glyph-cache-overflow`, `glyph-scaling`,
  `inter-hinting`, `text-color-mix`, `text-glyph-lsb`, `text-mixed-color-colrv1`,
  `text-mixed-color-nocairo` and `text-tiny-3d-scale-nocairo`.
- Rendered in the frame of the old bounds, those ten match their references to the
  last bit with the GL renderer, and the nine that apply to cairo do with cairo.

A merge request has to regenerate those ten reference pictures.
