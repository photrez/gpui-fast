use gpui::{
    custom_cursor::{rasterize_custom_cursor, CursorPixelFormat},
    ActiveCursor, CursorStyle, CustomCursorId, CustomCursorSpec,
};
use gpui_util::collections::FxHashMap;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyCursor, HCURSOR, LR_DEFAULTCOLOR,
};

use crate::load_cursor;

const DEFAULT_CURSOR_BASE_SIZE: u32 = 32;
const MIN_CURSOR_BASE_SIZE: u32 = 32;
const MAX_CURSOR_BASE_SIZE: u32 = 128;
const MIN_CURSOR_PIXELS: f32 = 16.0;
const MAX_CURSOR_PIXELS: f32 = 256.0;
const RT_CURSOR_VERSION: u32 = 0x0003_0000;

pub(crate) struct WindowsCursorRegistry {
    active_cursor: ActiveCursor,
    specs: FxHashMap<CustomCursorId, CustomCursorSpec>,
    cursor_base_size: u32,
    cache: FxHashMap<(CustomCursorId, u32, u32), HCURSOR>,
}

impl WindowsCursorRegistry {
    pub(crate) fn new() -> Self {
        Self {
            active_cursor: ActiveCursor::System(CursorStyle::Arrow),
            specs: FxHashMap::default(),
            cursor_base_size: read_cursor_base_size(),
            cache: FxHashMap::default(),
        }
    }

    pub(crate) fn set_active_cursor(&mut self, cursor: ActiveCursor) -> bool {
        if self.active_cursor == cursor {
            return false;
        }
        self.active_cursor = cursor;
        true
    }

    pub(crate) fn register(&mut self, id: CustomCursorId, spec: CustomCursorSpec) {
        self.specs.insert(id, spec);
    }

    pub(crate) fn take_unregistered(&mut self, id: CustomCursorId) -> Vec<HCURSOR> {
        let removed = self.specs.remove(&id);
        if self.active_cursor == ActiveCursor::Custom(id) {
            let fallback = removed.map_or(CursorStyle::Arrow, |spec| spec.fallback);
            self.active_cursor = ActiveCursor::System(fallback);
        }
        let mut evicted = Vec::new();
        self.cache.retain(|&(cached_id, _, _), &mut handle| {
            if cached_id == id {
                evicted.push(handle);
                false
            } else {
                true
            }
        });
        evicted
    }

    pub(crate) fn refresh_cursor_base_size(&mut self) -> (bool, Vec<HCURSOR>) {
        let next_size = read_cursor_base_size();
        if next_size == self.cursor_base_size {
            return (false, Vec::new());
        }
        self.cursor_base_size = next_size;
        let evicted = self.cache.drain().map(|(_, handle)| handle).collect();
        (true, evicted)
    }

    pub(crate) fn resolve_for_scale(&mut self, scale_factor: f32) -> Option<HCURSOR> {
        match self.active_cursor {
            ActiveCursor::Hidden => None,
            ActiveCursor::System(style) => load_cursor(style),
            ActiveCursor::Custom(id) => self.resolve_custom(id, scale_factor),
        }
    }

    fn resolve_custom(&mut self, id: CustomCursorId, scale_factor: f32) -> Option<HCURSOR> {
        let Some(spec) = self.specs.get(&id) else {
            return load_cursor(CursorStyle::Arrow);
        };
        let (target_width, target_height) =
            target_cursor_dimensions(spec, scale_factor, self.cursor_base_size);
        let key = (id, target_width, target_height);
        if let Some(&cached) = self.cache.get(&key) {
            return Some(cached);
        }
        if let Some(handle) = create_hcursor_from_spec(spec, target_width, target_height) {
            self.cache.insert(key, handle);
            return Some(handle);
        }
        load_cursor(spec.fallback)
    }
}

impl Drop for WindowsCursorRegistry {
    fn drop(&mut self) {
        let evicted = self.cache.drain().map(|(_, handle)| handle).collect();
        destroy_cursors(evicted);
    }
}

pub(crate) fn destroy_cursors(handles: Vec<HCURSOR>) {
    for handle in handles {
        if !handle.is_invalid() {
            unsafe {
                let _ = DestroyCursor(handle);
            }
        }
    }
}

fn read_cursor_base_size() -> u32 {
    windows_registry::CURRENT_USER
        .open(r"Control Panel\Cursors")
        .and_then(|key| key.get_u32("CursorBaseSize"))
        .unwrap_or(DEFAULT_CURSOR_BASE_SIZE)
        .clamp(MIN_CURSOR_BASE_SIZE, MAX_CURSOR_BASE_SIZE)
}

fn target_cursor_dimensions(
    spec: &CustomCursorSpec,
    scale_factor: f32,
    cursor_base_size: u32,
) -> (u32, u32) {
    let base_ratio = cursor_base_size as f32 / DEFAULT_CURSOR_BASE_SIZE as f32;
    let total_scale = scale_factor.max(0.5) * base_ratio;
    let width = (f32::from(spec.logical_size.width) * total_scale)
        .round()
        .clamp(MIN_CURSOR_PIXELS, MAX_CURSOR_PIXELS) as u32;
    let height = (f32::from(spec.logical_size.height) * total_scale)
        .round()
        .clamp(MIN_CURSOR_PIXELS, MAX_CURSOR_PIXELS) as u32;
    (width, height)
}

pub(crate) fn build_rt_cursor_dib(
    straight_bgra_top_down: &[u8],
    width: u32,
    height: u32,
    hot_x: u32,
    hot_y: u32,
) -> Option<Vec<u8>> {
    let row_bytes = (width as usize).checked_mul(4)?;
    let xor_bytes = row_bytes.checked_mul(height as usize)?;
    if straight_bgra_top_down.len() < xor_bytes || width == 0 || height == 0 {
        return None;
    }
    let and_stride = ((width as usize).div_ceil(32)) * 4;
    let and_bytes = and_stride.checked_mul(height as usize)?;
    let total_bytes = 4usize
        .checked_add(40)?
        .checked_add(xor_bytes)?
        .checked_add(and_bytes)?;

    let mut buffer = Vec::with_capacity(total_bytes);
    // 4-byte RT_CURSOR hotspot header (u16 x, u16 y).
    buffer.extend_from_slice(&(hot_x.min(u16::MAX as u32) as u16).to_le_bytes());
    buffer.extend_from_slice(&(hot_y.min(u16::MAX as u32) as u16).to_le_bytes());

    // 40-byte BITMAPINFOHEADER with doubled height for XOR + AND masks.
    buffer.extend_from_slice(&40u32.to_le_bytes());
    buffer.extend_from_slice(&(width as i32).to_le_bytes());
    buffer.extend_from_slice(&(height.checked_mul(2)? as i32).to_le_bytes());
    buffer.extend_from_slice(&1u16.to_le_bytes());
    buffer.extend_from_slice(&32u16.to_le_bytes());
    buffer.extend_from_slice(&0u32.to_le_bytes());
    buffer.extend_from_slice(&(xor_bytes as u32).to_le_bytes());
    buffer.extend_from_slice(&0i32.to_le_bytes());
    buffer.extend_from_slice(&0i32.to_le_bytes());
    buffer.extend_from_slice(&0u32.to_le_bytes());
    buffer.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up straight BGRA8 XOR image.
    for row in (0..height as usize).rev() {
        let start = row * row_bytes;
        buffer.extend_from_slice(&straight_bgra_top_down[start..start + row_bytes]);
    }
    // Zeroed 1bpp AND mask; alpha channel governs transparency for 32bpp cursors.
    buffer.resize(total_bytes, 0);
    Some(buffer)
}

pub(crate) fn create_hcursor_from_spec(
    spec: &CustomCursorSpec,
    target_width: u32,
    target_height: u32,
) -> Option<HCURSOR> {
    let (pixels, hot_x, hot_y) = rasterize_custom_cursor(
        spec,
        target_width,
        target_height,
        CursorPixelFormat::StraightBgra8,
    )?;
    let dib = build_rt_cursor_dib(&pixels, target_width, target_height, hot_x, hot_y)?;
    let hicon = unsafe {
        CreateIconFromResourceEx(&dib, false, RT_CURSOR_VERSION, 0, 0, LR_DEFAULTCOLOR).ok()?
    };
    if hicon.is_invalid() {
        return None;
    }
    Some(HCURSOR(hicon.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size, CustomCursorFrame};
    use smallvec::smallvec;
    use std::sync::Arc;

    #[test]
    fn rt_cursor_dib_layout_and_create_destroy_roundtrip() {
        let mut rgba = vec![0u8; 32 * 32 * 4];
        // Top-left pixel opaque red.
        rgba[0] = 255;
        rgba[1] = 0;
        rgba[2] = 0;
        rgba[3] = 255;
        let spec = CustomCursorSpec {
            logical_size: size(px(32.0), px(32.0)),
            hotspot: point(px(4.0), px(6.0)),
            frames: smallvec![CustomCursorFrame {
                width: 32,
                height: 32,
                rgba: Arc::from(rgba),
            }],
            fallback: CursorStyle::Arrow,
        };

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

        let handle = create_hcursor_from_spec(&spec, 48, 48).expect("CreateIconFromResourceEx");
        assert!(!handle.is_invalid());
        destroy_cursors(vec![handle]);
    }
}
