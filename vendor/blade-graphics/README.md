# Blade Graphics 0.7.1

This is the source and Cargo manifest of
[blade-graphics 0.7.1](https://crates.io/crates/blade-graphics/0.7.1), built
from upstream revision
[88b6c64](https://github.com/kvark/blade/tree/88b6c64cd7a32dd933acc4e5266808a07143ce84).
The workspace patches this version in for GPUI and blade-util.

Orbit adds two Vulkan methods. `Surface::try_acquire_frame` reports an
out-of-date swapchain before callers record commands for its image.
`Context::submit_with_present_status` reports an out-of-date presentation
and returns the sync point for the commands that were already submitted.
The existing entry points retain their behavior. GPUI's Wayland backend uses
the new methods to recreate the swapchain and retry the latest scene.
