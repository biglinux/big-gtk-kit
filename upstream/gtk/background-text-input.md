# A window in the background takes the program's text input

In a program with two windows, accents typed in one appear in a field of the other,
which is not in use and may be out of sight. Plain letters still go to the right
window, so `a ´a ´e b` leaves `ab` in one and `áé` in the other. Anything that comes
through the text input goes the same way: emoji, an input method's words, and the
letters composed for a password field.

GTK has one `zwp_text_input_v3` for each display, and `GtkIMContextWaylandGlobal`
holds one `current` context, the last one told `gtk_im_context_focus_in()`
(`gtk/gtkimcontextwayland.c`). `gtk_window_root_set_focus()` (`gtk/gtkwindow.c`) calls
`synthesize_focus_change_events()` whether the window is active or not, so a focus
that moves in a window behind tells its new field that the focus came. The field
becomes `current`, and the window in use has no more events to take it back with:
its own field never lost the focus. `gtk_widget_set_has_focus()`, called next to it,
does check `is_active`. The same in 4.24.2 and on main 5507fb5481.

## Steps to reproduce

On a compositor that composes dead keys and sends the result through the text input:

1. Open a window with a `GtkSearchEntry` and, below it, a button with the focus.
2. Open a second window of the same program with a `GtkTextView`, and type in it.
3. From a timer, hide the button: the focus of the first window goes to its field.
4. Type `´a` in the second window: `á` appears in the first.

## A fix

`gtk_im_context_wayland_focus_in()` leaves the input alone while the window of its
widget is not active, and a window that becomes active tells the last context left
alone again: its focus controllers already hold `is-focus`, so the crossing sent then
changes nothing for them. That context may not be the focus widget's, as when a list
hands what is typed to a search field (`gtk_search_entry_set_key_capture_widget`). No
patch is written.

## In our programs

`src/typing.rs` stands in front of `focus_in` and `focus_out` of `GtkIMContextWayland`.
A field of a window that is not active waits, and takes the input when its window
becomes active, unless its focus left before.
