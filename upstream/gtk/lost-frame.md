# A frame the driver drops stops its window for good

A window stops drawing, takes no resize and shows no answer to clicks and keys, while
the other windows of the program go on. Seen on a GTX 1660 Ti (driver 620.85.02,
`egl-wayland2` 1.0.3) under GTK 4.24.2 with the GL renderer, in the first frame after a
window left its maximized size, on a machine whose kernel log had the driver refused
contiguous memory again and again (`NV_ERR_NO_MEMORY`).

`gdk_wayland_gl_context_end_frame()` asks for a frame callback, then calls the parent's
`end_frame`, which swaps, and `on_frame_clock_after_paint()` freezes the surface until
the callback comes. `wl_surface.frame` counts from the next `wl_surface.commit`, which
the driver sends inside the swap. `eplWlSwapBuffers()` returns without that commit when
any step before it fails: a new swapchain, the fence of the frame, or its import into
the timeline of the buffer. The compositor then holds a callback of a commit that never
comes, and GDK draws nothing until it does.

GDK does not read what `eglSwapBuffers()` returns, and reading it is not enough: with
the import refused, `eplWlSwapBuffers()` returns `EGL_FALSE`, and the driver's
`eglSwapBuffers()` still returns `EGL_TRUE` with `EGL_SUCCESS`.
`gdk_wayland_vulkan_context_end_frame()` has the same order, and a failed
`vkQueuePresentKHR()` only prints a warning; that case was not tried.

## Steps to reproduce

Preload a library whose `drmSyncobjImportSyncFile()` returns -1 while a file exists,
start a GTK program with `GSK_RENDERER=gl` and `GDK_DISABLE=vulkan` on NVIDIA, create
the file, change the window and remove the file: `WAYLAND_DEBUG=client` shows
`wl_surface.frame` with no `wl_surface.commit` after it, and nothing else of that
surface from there on.

## A fix

In the driver, `EGL_FALSE` and an error for a swap that sent nothing. In GDK, a commit
of its own when the swap reports a failure, and the lost frame drawn whole afterwards.

## In our programs

`src/lost_frame.rs` commits the surface when a frame has had no answer for two seconds,
and has the next frame draw the whole window.
