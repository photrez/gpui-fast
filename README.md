# Photrez dependency pin (0.1.13)

This branch ships `gpui-fast` and `gpui-fast-linux` 0.1.13 with `App::set_pointer_hidden`
for custom canvas cursors (brush ring, tool icons). Upstream PR targets longbridge/gpui-fast.

Pin from image-studio:

```toml
[patch.crates-io]
gpui-fast = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", branch = "release/0.1.13-photrez-pointer" }
gpui-fast-linux = { git = "https://github.com/photrez/gpui-fast", rev = "<sha>", package = "gpui-fast-linux" }
```
