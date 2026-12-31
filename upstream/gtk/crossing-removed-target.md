# A focus or pointer handler that removes the widget left never returns

A program stops answering, printing `gtk_widget_get_parent: assertion 'GTK_IS_WIDGET
(widget)' failed` without end (one million lines in three seconds), when a handler of
`GtkEventControllerFocus:contains-focus` or `::leave` takes the widget the keyboard
left out of the tree. The same in a `GtkEventControllerMotion` handler reads a null
pointer.

`synthesize_focus_change_events()` (`gtk/gtkwindow.c`) tells every widget from the old
focus up that the focus left, then every widget down to the new focus that it came. In
each of the two loops the common ancestor is told with another walk up the live tree:
from the new focus while the focus leaves, to fill `new_descendent`, and from the old
focus while it comes, to fill `old_descendent`:

```c
for (w = old_focus; w != ancestor; w = gtk_widget_get_parent (w))
```

Once a handler has removed the widget such a walk starts from, or a parent of it below
the ancestor, the walk goes past the top of the removed tree and `ancestor` never comes.
Removing the old focus stops the second loop; removing the new one, the first.
`gtk_synthesize_crossing_events()` (`gtk/gtkmain.c` in 4.24, `gtk/gtkevents.c` on
main) has the same two loops with `_gtk_widget_get_parent()`, which does not check its
argument. Both are the same in 4.24.2 and on main 5507fb5481.

## Steps to reproduce

```c
static void
left (GtkEventControllerFocus *focus, GParamSpec *pspec, GtkWidget *button)
{
  GtkWidget *box = gtk_event_controller_get_widget (GTK_EVENT_CONTROLLER (focus));

  if (!gtk_event_controller_focus_contains_focus (focus) && gtk_widget_get_parent (button))
    gtk_box_remove (GTK_BOX (box), button);
}
```

Connect it to `notify::contains-focus` of a controller on a box that holds `button`,
focus the button, then focus a widget outside the box.

A list that applies its new order once the keyboard leaves it does this: a
`GListStore` that moves an item removes the row's widget.

## A fix

`w && w != ancestor` ends the walk. It is not enough alone:
`check_crossing_invariants()`, compiled with `G_ENABLE_DEBUG`, asserts on the live tree
that the old target is still under `old_descendent`, and stops a development build of
GTK in the same case. Either the two paths are taken before any handler runs, with a
reference on each widget, or the assertion lets a removed target through.

## In our programs

A handler that changes the tree when the focus or the pointer leaves does it from an
idle source, after GTK has finished.
