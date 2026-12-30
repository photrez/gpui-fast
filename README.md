# Photrez dependency pin (0.1.25)

This branch ships `gpui-fast`, `gpui-fast-apple`, `gpui-fast-linux`,
`gpui-fast-macos`, `gpui-fast-windows`, and `gpui-fast-d3d11` 0.1.25 for the
Photrez editor. It adds:

- `App::set_pointer_hidden` and Linux pointer hold (Wayland and X11) for custom
  canvas cursors.
- Cross-platform custom cursor registration and unified `ActiveCursor`
  (`System`, `Custom`, `Hidden`) with declarative `Style::custom_cursor`,
  imperative zero-redraw `Window::set_hitbox_cursor`, and per-window DPI/Retina
  native cursor backends on Windows (`CreateIconFromResourceEx`), macOS
  (`NSBitmapImageRep`/`NSCursor`), and Linux (Wayland `wl_shm`/`wp_viewport`
  and X11 RENDER).
- `PlatformWindow::gpu_device()` / `Window::gpu_device()` exposing the active
  D3D11 (Windows) or Metal device + shared command queue (macOS) handle and a
  monotonic device generation counter.
- External GPU-owned dynamic texture registration on `gpui-fast`,
  `gpui-fast-d3d11`, and `gpui-fast-apple`
  (`DynamicTexturePlatform::register_gpu_texture` / `update_gpu_texture`,
  `Window::create_gpu_dynamic_texture` / `update_gpu_dynamic_texture`),
  rendered through GPUI's standard `DynamicTexture` / `PolychromeSprite`
  pipeline with generation-guarded draws and clean cleanup on teardown or
  device loss.

Pin from image-studio:

```toml
[patch.crates-io]
gpui-fast = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>" }
gpui-fast-apple = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-apple" }
gpui-fast-linux = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-linux" }
gpui-fast-macos = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-macos" }
gpui-fast-windows = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-windows" }
gpui-fast-d3d11 = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-d3d11" }
```
