# Photrez dependency pin (0.1.25)

This branch ships `gpui-fast`, `gpui-fast-linux`, `gpui-fast-windows`, and
`gpui-fast-d3d11` 0.1.25 for the Photrez editor. It adds:

- `App::set_pointer_hidden` and Linux pointer hold (Wayland and X11) for custom
  canvas cursors.
- `PlatformWindow::gpu_device()` / `Window::gpu_device()` exposing the active
  D3D11 device handle and a monotonic device generation that advances on
  device-loss recovery.
- External GPU-owned dynamic texture registration on `gpui-fast` and
  `gpui-fast-d3d11` (`DynamicTexturePlatform::register_gpu_texture` /
  `update_gpu_texture`, `Window::create_gpu_dynamic_texture` /
  `update_gpu_dynamic_texture`), rendered through GPUI's standard
  `DynamicTexture` / `PolychromeSprite` pipeline with generation-guarded draws
  and immediate dead-SRV cleanup on device loss.

Pin from image-studio:

```toml
[patch.crates-io]
gpui-fast = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>" }
gpui-fast-linux = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-linux" }
gpui-fast-windows = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-windows" }
gpui-fast-d3d11 = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-d3d11" }
```
