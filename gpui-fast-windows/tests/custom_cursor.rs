#![cfg(target_os = "windows")]

use gpui::{
    custom_cursor::{rasterize_custom_cursor, CursorPixelFormat},
    point, px, size, CursorStyle, CustomCursorFrame, CustomCursorSpec,
};
use gpui_platform_windows::custom_cursor_test::{build_rt_cursor_dib, create_and_destroy_hcursor};
use std::sync::Arc;

#[test]
fn rt_cursor_dib_layout_and_create_destroy_roundtrip() {
    let mut rgba = vec![0u8; 32 * 32 * 4];
    // Top-left pixel opaque red.
    rgba[0] = 255;
    rgba[1] = 0;
    rgba[2] = 0;
    rgba[3] = 255;
    let spec = CustomCursorSpec::new(
        size(px(32.0), px(32.0)),
        point(px(4.0), px(6.0)),
        CustomCursorFrame {
            width: 32,
            height: 32,
            rgba: Arc::from(rgba),
        },
        CursorStyle::Arrow,
    );

    let (pixels, hot_x, hot_y) =
        rasterize_custom_cursor(&spec, 32, 32, CursorPixelFormat::StraightBgra8).unwrap();
    assert_eq!((hot_x, hot_y), (4, 6));
    let dib = build_rt_cursor_dib(&pixels, 32, 32, hot_x, hot_y).unwrap();
    assert_eq!(u16::from_le_bytes([dib[0], dib[1]]), 4);
    assert_eq!(u16::from_le_bytes([dib[2], dib[3]]), 6);
    assert_eq!(u32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]), 40);
    assert_eq!(i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]), 32);
    assert_eq!(i32::from_le_bytes([dib[12], dib[13], dib[14], dib[15]]), 64);

    // Top-left pixel lands in the last XOR row (bottom-up) as straight BGRA [0, 0, 255, 255].
    let top_row_offset = 44 + 31 * 32 * 4;
    assert_eq!(&dib[top_row_offset..top_row_offset + 4], &[0, 0, 255, 255]);

    assert!(create_and_destroy_hcursor(&spec, 32, 32));
    assert!(create_and_destroy_hcursor(&spec, 48, 48));
    assert!(create_and_destroy_hcursor(&spec, 64, 64));
}
