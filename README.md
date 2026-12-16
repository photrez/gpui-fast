# Photrez dependency pin (0.1.13)

This branch ships `gpui-fast`, `gpui-fast-linux` and `gpui-fast-windows` 0.1.13
for the Photrez editor. It adds `App::set_pointer_hidden` for custom canvas
cursors (brush ring, tool icons), the Linux pointer hold, and the external
texture presentation seam: `PlatformWindow::gpu_device()` and
`Window::paint_external_texture()`. Upstream PR targets longbridge/gpui-fast.

Pin from image-studio:

```toml
[patch.crates-io]
gpui-fast = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>" }
gpui-fast-linux = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-linux" }
gpui-fast-windows = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-windows" }
```
