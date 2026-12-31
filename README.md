# big-gtk-kit

GTK4 building blocks shared by the BigLinux Rust programs, the crates those
programs are built on (`shared/`), and the tools that check them. A piece of
the `big-gtk-kit` crate enters only when it is GTK-generic, used by more than
one program or backed by a measurement, and it depends on GTK, libadwaita and
a few small crates (cairo-rs, gdk4-wayland on Linux, futures-channel, log),
never on code of any application.

When GTK or libadwaita gets something wrong, the kit works around it with a
different way of doing the same thing; its code never relies on a patched
library. A workaround that can tell the faulty state at run time checks for it
first, so a fixed library leaves it idle; the others stay in force on a fixed
library too: a list from `directory::unwatched` never follows its folder,
whatever GTK runs. Fixes to send upstream are kept apart, in `upstream/`.

The `big-gtk-kit` crate needs GTK 4.22 and libadwaita 1.9 or newer, the
crates in `shared/` GTK 4.24; BigLinux ships GTK 4.24 and libadwaita 1.10.
Older libraries are not supported. Every crate here needs Rust 1.100.

## Use

Rust, as a Cargo git dependency:

```toml
big-gtk-kit = { git = "https://github.com/biglinux/big-gtk-kit", rev = "<commit>" }
```

`deny.toml` in each consumer allows git sources from the `biglinux` GitHub
organization only.

`big-item-view/` is a second crate in this workspace: one drawn, virtualized
widget for an icon grid, a column flow or rows with columns. Five thousand rows
with three columns and their headings, in a 1100×760 window, are 46 widgets for
the whole window, as are none; a `GtkColumnView` with the same columns makes
1 460, a row, three cells and three labels for each row it builds (GTK
4.22.5, counted by the `tools/` census). Colored icons come from the caller's
`IconLoader`, else GTK's icon theme draws them.

```toml
big-item-view = { git = "https://github.com/biglinux/big-gtk-kit", rev = "<commit>" }
```

`shared/` holds the crates the BigLinux programs are built on, above the kit:
`big-os-kit` (GTK-free system calls, storage, processes), `big-image` (image
loading in glycin's sandbox), `big-relm4-components` (Relm4 and libadwaita
components), `big-app-kit` (the application shell) and `big-testkit` (the test
harness). Each is a git dependency the same way, at the same revision as the
kit. `big-image` calls what only this repository's copy of glycin has
(`third_party/glycin/BIGLINUX-PATCH.md`), and Cargo reads
`[patch]` only in the workspace it builds, so a program that uses it names the
copy in its own `Cargo.toml`:

```toml
[patch.crates-io]
glycin = { git = "https://github.com/biglinux/big-gtk-kit", rev = "<commit>" }
```

`shared/clippy.toml` holds their bans and `rules/` their ast-grep rules: a
program copies the entries of the owners it calls.

A program pins every kit crate at one revision. From its root,

```sh
python3 path/to/big-gtk-kit/scripts/kit_revision.py --check
```

checks that every tracked `Cargo.toml` pins the kit by one `rev`, every
`Cargo.lock` resolves it to that revision, and each fuzz workspace's lockfile
is current.

The Python programs carry their own copy of the Python port (`big_gtk_kit`:
`install()` with the tooltip card, the dialog focus fix and the popup-parent
release), so they need nothing from this repository.

## Install

```rust
app.connect_startup(|_| big_gtk_kit::install());
```

This turns on what needs no change at the call sites:

- the tooltip card below;
- taking the focus out of every `AdwDialog` as it closes: otherwise a dialog
  opened over a window where nothing had the focus kept its whole widget tree
  (libadwaita 1.9 restores no focus, GTK 4.22 loses the reference it then
  takes), 22 of 25 measured, every `AdwShortcutsDialog` over 120 objects;
- releasing the parent surface of every Wayland popup: GDK never drops the
  reference a popup takes on it, so every window that showed a popover, menu or
  tooltip kept its surface after closing, 25 of 25 measured (GTK 4.22 through
  4.25.0, still so on `main`; it runs on those releases only, since on one that
  drops the reference itself it would unreference the surface twice, so any
  other release leaks; a test fails on a GTK that belongs on the other side of
  that list);
- under the Cairo renderer (`GSK_RENDERER=cairo`), libadwaita's window shadows
  restated so their fade to backdrop changes colors only: GTK keeps every
  blurred shadow corner it draws, keyed by blur and size, and each frame of
  libadwaita's fade has new ones, 2.2 MB a minute for a window losing the
  focus 70 times a minute without this; every state draws the same pixels
  (GTK 4.24.1, still so on `main`; libadwaita 1.10, left off under
  `GTK_THEME` or granite, where its stylesheet is not in use, and once that
  stylesheet changes these rules);
- turning a `GtkSwitch` at once, with animations on, when it is off screen or
  its window is suspended (screens off, covered): GTK changes a switch's state
  on the last frame of its slide, so a key or a screen reader's action on it
  waited until the window was seen again (GTK 4.22 through 4.25.0, still so on
  `main`);
- 4 px around a `boxed-list` that is alone in a scrolled window, which cuts the
  outline of the card without them. They add to the list's own margins, so a
  program drops the ones it set for this. A scrolled window with the `card`
  class gets none;
- choosing the font a person presses Enter on in `GtkFontDialog`: a search
  leaves no font chosen and the first arrow moves only the focus to the list, so
  Enter there answers with no font and no error, and gtk-rs crashes the program
  reading it (GTK 4.24, still so on `main`);
- closing the open menu or popover before another one opens beside it; one with
  `autohide` off stays, and nothing with it on opens from inside one that a menu
  holds. A screen reader opens the second with the first still up; GDK refuses
  it, keeps the grab it took for it, and no window of the program answers a click
  after that (GTK 4.24);
- keeping the widget that loses the keyboard until the change of focus is over:
  a selectable label that takes the focus from a button just removed reads that
  button after it was freed (GTK 4.24, still so on `main`);
- bringing back a window whose frame the graphics driver lost: NVIDIA's EGL,
  refused memory by the kernel, drops a frame and reports it shown, and GDK
  waits without end for the answer to it, so the window neither draws nor
  follows a resize (`upstream/gtk/lost-frame.md`). A window or a menu that
  stopped has its request sent again and is drawn whole, within five seconds;
  the check wakes a program that draws once in two seconds at most, and ends
  seconds after the last frame. A window stays out when the frame lost was its
  first, or the one the check itself had it draw;
- typing accents, emoji and input methods in the window in use: a program's
  windows share one text input, and a field that gets the focus in a window
  behind takes it, so what the compositor composes goes there unseen (GTK 4.24,
  still so on `main`; `upstream/gtk/background-text-input.md`).

## Workarounds

Clippy enforces the ones that stand in for a single call: copy the entries of
this repository's `clippy.toml` into the program's own. `dialog::present_kept`,
`popover`, `timer` and `accessible::name` change how a call is used, which a
lint cannot see; the ast-grep rules under `rules/` find the hand-made copies of
the last three.

| Use | Instead of | Why (measured) |
|---|---|---|
| `accessible::name` | `update_property` with a label, on a button that shows text | GTK names the button after its text, by a relation that outranks the property: the given name is never announced |
| `accessible::relate` | `update_relation` | gtk-rs 0.11 leaks the target list on every call |
| `announce::announce`, `announce_from_window` | `AccessibleExt::announce` | GTK 4.22 to 4.24 calls a NULL function where the accessibility bus is missing, and the process dies |
| `alert::choose`, `choose_future` | `AlertDialogExtManual::choose` | libadwaita-rs 0.9 keeps every dialog asked that way |
| `alert::Alert` | `adw::AlertDialog::new`, `builder` | libadwaita 1.9 leaves three breakpoints of every dialog shown as a sheet behind, about 1.8 KB an opening; an `Alert` made for a parent in an `AdwWindow` asks again with a dialog already made; add responses, connect `closed` and downgrade through it (a `WeakAlert` from an earlier question stops upgrading) |
| `breakpoint::add` | `add_breakpoint` | libadwaita up to 1.10 never releases a window's breakpoints, and leaves their handlers aimed at the freed window; it also moves the keyboard to the header when a breakpoint changes, and writes into freed memory when the widget that had it outlives the window; an `sp` length grows with the text scale alone, not with a larger interface font |
| `css::add_provider_for_widget_lifetime` | `style_context_add_provider_for_display` per widget | the display keeps the provider and its rules |
| `css::install`, `css::DisplaySheet` | `style_context_add_provider_for_display` | the display keeps every provider it is given: a sheet added again restyles every window for nothing |
| `css::provider` | `CssProvider::new` | a program's provider answers `prefers-color-scheme`, `prefers-contrast` and `prefers-reduced-motion` from its own properties, light and no preference, whatever the system says |
| `dialog::Dialog` | `adw::Dialog::new`, `builder` | the same three breakpoints per opening; a `Dialog` shows one already made, as `Alert` does; one kept and presented again stays an `adw::Dialog` |
| `dialog::present_kept` | building `AdwShortcutsDialog` per opening | its sections and models outlive it (libadwaita 1.9); one kept and presented by hand opens again without the keyboard focus and ignores Escape (libadwaita 1.10) |
| `dropdown::build`, `build_drop_down`, `from_strings`, `named_drop_down` | `adw::ComboRow::new`, `ComboRowBuilder::build`, `DropDown::new`, `from_strings`, `DropDownBuilder::build` | the default factories of GTK and libadwaita leave each choice unnamed for a screen reader, and `AdwComboRow` cuts it at 20 characters; their search asks for the accents of a choice; without an expression it lists every choice whatever is typed; a search that finds nothing leaves the popup empty without a word; `named_drop_down` reads the field and its choice where GTK names a drop-down after its choice alone |
| `file_dialog::present`, `present_multiple` | `gtk::FileDialog::new`, `builder` | GTK 4.24 asks the desktop's picker through the portal too, but never answers when that call fails; these ask the portal themselves, so a refusal comes back as an error and no portal falls back to GTK's dialog |
| `directory::unwatched` | `gtk::DirectoryList::new`, `builder` | GTK 4.22 to 4.24 (still so on `main`) frees a watched list's queued change while its file lookup runs, and the answer reads freed memory: a crash when lists are rebuilt while files arrive; the list does not follow its folder, so make it again when the folder changes |
| `menu::append_shared_section`, `append_refilled_section` (items vary per build) | `gio::Menu::append_section` | GTK 4.22's menu tracker keeps every section it shows |
| `password::password_row` | `PasswordEntryRow::new`, `build()` | libadwaita 1.9 keeps the buffer, and the password |
| `password::take_text` | `EditableExt::text` on a password field | its `GString` is freed with the password in it |
| `popover::auto_unparent_on_close`, `unparent_on_parent_teardown` (one kept and opened again) | a popover left on `set_parent` | GTK pins it, and its tree, to the widget forever |
| `print::preview_in_viewer` | a `gtk::PrintOperation` with no `preview` handler | GTK 4.24's own preview frees its surface twice when the operation does not block, and aborts the program |
| `slider::with_range`, `slider::build` | `Scale::new`, `with_range`, `ScaleBuilder::build` | a `GtkScale` takes every wheel turn over it, so scrolling a page moves the slider under the pointer |
| `source::remove` | `glib::SourceId::remove` | panics, and so aborts the program, when the source already ran |
| `split_view::set_show_content` | `NavigationSplitView::set_show_content` | libadwaita up to 1.10 ends the change in an idle that holds no reference: a window closed right after it has the idle write into freed memory |
| `switch::set_active` | `Switch::set_active` | GTK 4.22 cancels a click's slide on an unchanged value |
| `timer::OnceTimer` | a `timeout_add_local_once` id kept to cancel | GLib gives the id of a timer that ran to another source, which the cancel then removes |
| `toggle::set_child` | `adw::Toggle::set_child`, `ToggleBuilder::child` | libadwaita up to 1.10 never releases the child, so every group built leaves a widget tree per toggle |
| `view_switcher::toggles_for` | `AdwViewStack`, `AdwInlineViewSwitcher` | leak their animation and a tree per page |
| `window_handle::build`, `header_bar` | `WindowHandle::new`, `WindowHandleBuilder::build`, `adw::HeaderBar::new`, `HeaderBarBuilder::build` | an insensitive button cannot be picked, so a press on it lands on the handle, and a double-click there maximizes the window |

`Alert` and `Dialog` take the parent when they are made, and
`present()`, `Alert::choose` and `Alert::choose_future` show them on it. A
parent inside an `AdwWindow` or `AdwApplicationWindow` gets a dialog already
made, shown as a sheet, which goes back once it has closed. No parent, or one
in any other window, gets a dialog of its own that is never reused:
libadwaita 1.9 cannot show a dialog that was once a sheet in a window of its
own, and such a dialog leaves no breakpoints behind anyway. Make them once the
parent is in its window.

Not reachable from a program, so left as they are: the three breakpoints of a
dialog made outside `Alert` and `Dialog` (an `AdwPreferencesDialog`, an
`AdwAboutDialog`, or one that must stay its own object, such as a Relm4 root
built per opening), breakpoints declared in `.ui` files, and GtkSourceView
5.20's completion (3 `GSignalGroup` and 4 `GtkAdjustment` per view with its
map).

## Tooltips

After `install()`, every `tooltip-text` and `tooltip-markup` of the program shows as
the BigLinux card, whether set in code, builders, relm4 `view!` or `.ui`
files, in light, dark and high contrast, with no change at the call sites. GTK keeps
deriving the accessible name and description from the tooltip.

- One card per window or popover, made on first hover; widgets carry nothing.
- 150 ms before the first card; moving on to a neighbor shows the next at once.
- A click, key, scroll or touch closes it; it stays closed on that widget.
- `tooltip::set_icon(&widget, Some("icon-name"))` adds an icon tile.
- `tooltip::set_show_when_inactive(true)` for panels, which are never active.
- `tooltip::set_follow_pointer(true)` anchors cards at the pointer's column.
- `tooltip::hide_all()` closes the card when a popup or preview is about to
  take its place without an input event.
- `tooltip::set_area_tips(&view, |view, x, y| ...)` gives a widget that draws
  its own items one tip per item, in place of answering GTK's `query-tooltip`.
- `tooltip::name_control(&widget, label)` gives a control one name: the tooltip
  a person reads and the label a screen reader announces. `icon_button`,
  `icon_toggle_button`, `icon_menu_button`, `custom_menu_button` and
  `labeled_icon_button` build named buttons.
- In a program made of modules, each linking its own copy of the kit, these
  settings and `hide_all` reach the copy that installed the cards: they live
  on the display, so call them once it is open.

`cargo run --example tooltip_demo` shows every case (`BIG_DEMO_DARK=1` for the
dark card, `BIG_DEMO_FOLLOW=1` to follow the pointer).

## Notices

`notice::build(kind, title, text, action)` makes the BigLinux inline alert: a
light tint of its kind's color (`Kind::Accent`, `Good`, `Warn`, `Bad`) edged
with it, the icon on a disc of that color, the title over an optional text,
and an optional button at the end. Under high contrast the edge takes the text
color. A screen reader hears a status, an alert for `Bad`, named by the title.
Use it in place of a box a program paints itself; `adw::Banner` stays the
choice for a bar at the top of a page.

`notice::set_status_disc(&page, Some(Kind::Bad))` puts an `adw::StatusPage`'s
symbolic icon on a disc of the kind's color, so a failure's page reads as one
instead of libadwaita's dimmed icon; `None` gives that icon back.

`cargo run --example notice_demo` shows the four kinds beside a failure's
page (`ADW_DEBUG_COLOR_SCHEME=prefer-dark` for dark,
`ADW_DEBUG_HIGH_CONTRAST=1` for high contrast).

## Option cards

A row that shows a setting's value opens a card of choices beside it, on the
window's overlay, joined to the row by a bridge. Two ways to open one:

- `side_card::SideCards`: a click or Enter opens it, with the focus on the
  current choice. Nothing opens on hover, so the pointer can cross the rows on
  its way elsewhere; settings pages and editors use it.
- `hover_card::HoverCards`: the pointer resting on a row opens its card, and
  the pointer may travel into it; a click or Enter opens it for the keyboard,
  which the pointer then never replaces. A short sidebar of options uses it.

Both place the card on the row's end side, the other side when only that has
room, or below the row when neither has, and report what happens as events
the owner passes back, so no handler holds a widget.

## The painted side of a settings window

On the BigLinux desktop, Settings opens each subject in a window whose side is
painted in one hue, with a picture, the subject's name and what it is for over
the menu. A program one of those subjects opens wears the same side:
`painted_side::paint(&sidebar, hue)` colors a sidebar and the list in it, and
`painted_side::head(&painted_side::picture(name), title, hint)` stands over the
menu. Under high contrast the side is one deep plain color.

Paint it only where `big_os_kit::compositor_session::painted_side()` says so: on
another desktop, or once the person gave the side back to the theme, the program
keeps its plain sidebar.

## Bars over a picture

`immersion::BigMediaImmersionController` shows the bars of a picture, video or
camera view on activity and fades them out once the person has only watched
for a moment. An open popover or a guard the program gives pins them; the
pointer resting on a bar and the keyboard focus in one do not. Idle bars stay
in the focus chain and the accessibility tree, and out of the pointer's way
unless it rests on them: a click there still reaches the control it stopped
on. Fully transparent, they draw nothing, so a video under them can still go
to a hardware plane.

`floating::install()` gives those bars their look by style class: `big-float`
(the plate and its edge, on a popover too), `big-float-island` and
`big-float-dock` (the shapes), `big-float-header` on a header bar over the
picture and `big-float-islands` to split that header into islands. The colors
are the theme's; the program picks at most a color scheme or a palette for its
whole window, and the opacity (`--big-float-opacity`). It keeps
`floating::EDGE_PX` from the window's edge and puts `flat` on the buttons,
which then take no relief from the desktop's theme.

## Checks

```sh
scripts/quality-check.sh
```

runs every check a change passes: formatting, Clippy, the tests with every
feature (the ignored ones too, and the patched glycin copy's, which the
workspace leaves out), the doc tests, the ast-grep rules, `cargo deny`, ruff
and the tools' own checks.

`tools/headless-gate.sh` runs the tests in a private KWin session with a home
of its own. The ignored tests take the activation, so they run one at a time;
seven read the AT-SPI bridge, and `mount_change_is_seen` runs under
`unshare -rm`, which needs unprivileged user namespaces. The print preview's test
reads its pages with poppler's `pdfinfo`. rustdoc runs the doc tests from
`TMPDIR`, which must allow execution.

Three tests of big-os-kit's document storage need the machine to offer what
they check is kept, and fail saying what is missing: the user in a second group
(`replaced_document_keeps_group`), a temporary directory on a file system that
takes access ACLs (`replaced_document_keeps_access_acl`) and seccomp filters on a
thread (`creation_without_renameat2_links`, which refuses `renameat2` there).

## tools/

Leak detection for GTK4 programs: a static checker for Rust sources, plus a
per-type sweep over open/close cycles with a GObject census and a reference
tracer that work on any GLib process. See `tools/README.md`.

## upstream/

Fixes to the libraries themselves, held until they are sent upstream: a note
for each fix, with a patch where there is one, and one test package per
library.
