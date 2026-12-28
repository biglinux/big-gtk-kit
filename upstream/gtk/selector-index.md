# GtkCssProvider: look up a node's rules by its name, id and classes

Computing the style of a widget walks the roots of every stylesheet's selector
tree. A root is the simple selector that decides first whether a rule can match,
and all but a few are a name, a class or an id the widget does not have. The
BigLinux desktop loads the sheets of libadwaita, BigStyle and its own programs,
hundreds of roots, so most of the time of a restyle goes into walking past them.

`selector-index.patch` applies on 4.24.1 and 4.24.2: three commits, the last one
this fix (4 files, +193 −48). The first two are backports it is written on, both
already on main: "css: one-pass selector match and change calculation"
(25178dd00a) and "css: reuse selector counts while building the tree"
(8dcb288753). `selector-index-main.patch` is the fix alone on main 5507fb5481.

## Change

- `GtkCssSelectorIndex` holds the tree with its roots in a hash table, open
  addressing and at most half full. `gtk_css_selector_index_match_all()` looks up
  the node's name, its id and each of its classes; only the other roots, such as
  `*`, a state or a position, are still tried on every node.
- `subdivide_infos()` prefers a selector the index can find as a root over one it
  cannot, since a root it finds costs nothing to the nodes it does not match.
- A root that is skipped would have added no change bit: a change of name, id or
  class always makes a new style, and those three are all the index looks up.
- `_gtk_css_selector_tree_match_print()` prints ids and classes before states.
  Which one is the root decided their order, so `:hover.a` could come out of
  `.a:hover`. One reference file of the parser tests changes to the order its
  source has.

## Test

GTK's own suite covers it. `VERIFY_TREE`, a check in `gtkcssprovider.c` that
matches every rule by itself and compares, is off in a normal build; it was
turned on for one run of each version.

| `meson test --suite css` | stock | patched | patched, `VERIFY_TREE` |
|---|---|---|---|
| 4.24.2 | 274 of 274 | 274 of 274 | 274 of 274 |
| main 5507fb5481 | 288 of 288 | 288 of 288 | 288 of 288 |

Run it with an empty `XDG_CONFIG_HOME`: the desktop's own theme changes what 8 or
9 of the tests read, in every version. The suite without `VERIFY_TREE` catches a
broken index: one test fails when only the first class is looked up, when the id is
not, and when the other roots are not tried.

## Measurements

The BigLinux shell with a Files and a Settings window in a hidden 1366×768
session, GTK 4.24.2 built twice with the same flags, both sessions run at the
same time over the same theme. Instructions of the main thread, in millions:

| | 4.24.2 | patched | |
|---|---|---|---|
| start of the shell | 1807 | 1537 | −15% |
| restyle of every window (1667 widgets, 445 new styles) | 76.8 | 26.2 | −66% |
| a second Files window, median of 3 | 434 | 310 | −28% |

The backports alone give about 6% of the start, 3% of the restyle and 1% of the
window.

The computed style of every node, printed at rest and in six forced states, light
and dark, is the same byte for byte in both: 14 of 14 dumps.

## Costs

- One pointer table for each provider: 8 bytes for each entry, 2 to 4 entries for
  each indexed root.
- A theme whose rules start with a state or `*` gains less: those roots are still
  tried on every node.
