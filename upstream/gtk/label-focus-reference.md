# GtkLabel: reads the previous focus widget after it was freed

A program can crash, or print `gtk_widget_is_ancestor: assertion
'GTK_IS_WIDGET (widget)' failed`, when the focus moves to a selectable label, or
to a label with links, from a widget that was just removed.

`gtk_label_grab_focus()` (`gtk/gtklabel.c`, the same in 4.24.2 and main) keeps the
focus widget of the window in `prev_focus` without a reference, moves the focus
with the parent class's `grab_focus`, and then asks
`gtk_widget_is_ancestor (prev_focus, widget)`. A widget removed from the window
stays its focus widget until the focus moves, and the window can hold the last
reference to it. The move drops that reference, and the label reads freed memory.

`label-focus-reference.patch` (2 files, +34 -4) applies on main 5507fb5481. On
4.24.2 the change to the label applies, and the test needs its last hunk, the line
that registers it, placed by hand.

## Steps to reproduce

Any dialog that takes a page away and shows a selectable text in its place does
this when the button pressed was on that page. The smallest case, with
`G_DEBUG=fatal-criticals`:

```c
window = gtk_window_new ();
box = gtk_box_new (GTK_ORIENTATION_VERTICAL, 0);
button = gtk_button_new ();
label = gtk_label_new ("Selectable");
gtk_label_set_selectable (GTK_LABEL (label), TRUE);
gtk_box_append (GTK_BOX (box), button);
gtk_box_append (GTK_BOX (box), label);
gtk_window_set_child (GTK_WINDOW (window), box);
gtk_window_present (GTK_WINDOW (window));

gtk_widget_grab_focus (button);
gtk_box_remove (GTK_BOX (box), button);
gtk_widget_grab_focus (label);
```

## Change

The label asks whether the previous focus was inside it before the focus moves.
`gtk_text_grab_focus()` already does it in this order.

## GTK's own tests

`/label/focus-after-removal` in `testsuite/gtk/label.c` stops on the critical
above without the change and passes with it.

## Until it is in GTK

`big_gtk_kit::install()` holds the widget that loses the focus until the change is
over (`src/focus.rs`).
