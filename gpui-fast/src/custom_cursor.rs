use crate::{CursorStyle, Pixels, Point, Size};
use anyhow::{ensure, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::{num::NonZeroU32, sync::Arc};

/// Process-local handle identifying a custom cursor registered with [`crate::App::register_custom_cursor`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct CustomCursorId(NonZeroU32);

impl CustomCursorId {
    pub(crate) fn new(id: NonZeroU32) -> Self {
        Self(id)
    }

    /// Returns the raw non-zero identifier value.
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

/// One straight-alpha RGBA8 raster representation for a custom cursor.
#[derive(Clone, Debug)]
pub struct CustomCursorFrame {
    /// Pixel width of this cursor bitmap.
    pub width: u32,
    /// Pixel height of this cursor bitmap.
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8 pixel data, top-to-bottom row-major.
    pub rgba: Arc<[u8]>,
}

/// Specification for registering a cross-platform custom cursor.
#[derive(Clone, Debug)]
pub struct CustomCursorSpec {
    /// Logical cursor size in platform-independent pixels (points).
    pub logical_size: Size<Pixels>,
    /// Cursor hotspot in top-left logical pixels within `logical_size`.
    pub hotspot: Point<Pixels>,
    /// One or more straight-alpha RGBA8 pixel frames (e.g. a 64x64 master or 1x/2x set).
    pub frames: SmallVec<[CustomCursorFrame; 2]>,
    /// System cursor fallback if the platform cannot materialize the custom bitmap.
    pub fallback: CursorStyle,
}

impl CustomCursorSpec {
    /// Creates a single-frame custom cursor specification.
    pub fn new(
        logical_size: Size<Pixels>,
        hotspot: Point<Pixels>,
        frame: CustomCursorFrame,
        fallback: CursorStyle,
    ) -> Self {
        let mut frames = SmallVec::new();
        frames.push(frame);
        Self {
            logical_size,
            hotspot,
            frames,
            fallback,
        }
    }

    /// Creates a multi-frame custom cursor specification from an iterator of frames.
    pub fn with_frames(
        logical_size: Size<Pixels>,
        hotspot: Point<Pixels>,
        frames: impl IntoIterator<Item = CustomCursorFrame>,
        fallback: CursorStyle,
    ) -> Self {
        Self {
            logical_size,
            hotspot,
            frames: frames.into_iter().collect(),
            fallback,
        }
    }

    /// Validates geometry, hotspot bounds, and frame buffer lengths.
    pub fn validate(&self) -> Result<()> {
        let logical_width = f32::from(self.logical_size.width);
        let logical_height = f32::from(self.logical_size.height);
        ensure!(
            logical_width.is_finite() && logical_width > 0.0,
            "custom cursor logical width must be finite and positive"
        );
        ensure!(
            logical_height.is_finite() && logical_height > 0.0,
            "custom cursor logical height must be finite and positive"
        );
        let hot_x = f32::from(self.hotspot.x);
        let hot_y = f32::from(self.hotspot.y);
        ensure!(
            hot_x.is_finite() && hot_y.is_finite(),
            "custom cursor hotspot must be finite"
        );
        ensure!(
            hot_x >= 0.0 && hot_x <= logical_width && hot_y >= 0.0 && hot_y <= logical_height,
            "custom cursor hotspot must lie within logical_size"
        );
        ensure!(
            !self.frames.is_empty(),
            "custom cursor spec must provide at least one frame"
        );
        for frame in &self.frames {
            ensure!(
                frame.width > 0 && frame.height > 0,
                "custom cursor frame dimensions must be positive"
            );
            let expected_len = (frame.width as usize)
                .checked_mul(frame.height as usize)
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| anyhow::anyhow!("custom cursor frame dimensions overflow"))?;
            ensure!(
                frame.rgba.len() == expected_len,
                "custom cursor frame RGBA buffer length mismatch: expected {expected_len}, got {}",
                frame.rgba.len()
            );
        }
        Ok(())
    }

    /// Selects the smallest frame at least as large as the target dimensions, else the largest frame.
    pub fn select_frame(
        &self,
        target_width: u32,
        target_height: u32,
    ) -> Option<&CustomCursorFrame> {
        let covering = self
            .frames
            .iter()
            .filter(|frame| frame.width >= target_width && frame.height >= target_height)
            .min_by_key(|frame| u64::from(frame.width) * u64::from(frame.height));
        covering.or_else(|| {
            self.frames
                .iter()
                .max_by_key(|frame| u64::from(frame.width) * u64::from(frame.height))
        })
    }

    /// Scales the logical hotspot into clamped physical pixel coordinates for `(target_width, target_height)`.
    pub fn scaled_hotspot(&self, target_width: u32, target_height: u32) -> (u32, u32) {
        let logical_width = f32::from(self.logical_size.width).max(f32::EPSILON);
        let logical_height = f32::from(self.logical_size.height).max(f32::EPSILON);
        let hot_x = ((f32::from(self.hotspot.x) / logical_width) * target_width as f32)
            .round()
            .clamp(0.0, target_width.saturating_sub(1) as f32) as u32;
        let hot_y = ((f32::from(self.hotspot.y) / logical_height) * target_height as f32)
            .round()
            .clamp(0.0, target_height.saturating_sub(1) as f32) as u32;
        (hot_x, hot_y)
    }
}

/// Active cursor state resolved per frame or hitbox across all platforms.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ActiveCursor {
    /// A standard platform system cursor.
    System(CursorStyle),
    /// A registered application custom cursor.
    Custom(CustomCursorId),
    /// The pointer is hidden while over the owning hitbox or window.
    Hidden,
}

impl Default for ActiveCursor {
    fn default() -> Self {
        Self::System(CursorStyle::Arrow)
    }
}

impl From<CursorStyle> for ActiveCursor {
    fn from(style: CursorStyle) -> Self {
        Self::System(style)
    }
}

/// Output pixel layout produced by [`resample_rgba_to_format`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CursorPixelFormat {
    /// Straight (non-premultiplied) BGRA8 bytes (`[B, G, R, A]`), used by Windows `RT_CURSOR` DIBs.
    StraightBgra8,
    /// Premultiplied little-endian ARGB8888 bytes (`[B, G, R, A]`), used by Wayland and little-endian X11.
    PremultipliedBgra8,
    /// Premultiplied big-endian ARGB8888 bytes (`[A, R, G, B]`), used by big-endian X11.
    PremultipliedArgb8,
}

/// Resamples a straight-alpha RGBA8 cursor bitmap in premultiplied space to prevent dark alpha fringes.
pub fn resample_rgba_to_format(
    source_rgba: &[u8],
    source_width: u32,
    source_height: u32,
    target_width: u32,
    target_height: u32,
    format: CursorPixelFormat,
) -> Vec<u8> {
    if source_width == 0 || source_height == 0 || target_width == 0 || target_height == 0 {
        return Vec::new();
    }
    let expected_source_len = (source_width as usize)
        .saturating_mul(source_height as usize)
        .saturating_mul(4);
    if source_rgba.len() < expected_source_len {
        return Vec::new();
    }

    let pixel_count = (target_width as usize).saturating_mul(target_height as usize);
    let mut output = vec![0u8; pixel_count.saturating_mul(4)];

    if source_width == target_width && source_height == target_height {
        for (source_pixel, dest_pixel) in
            source_rgba.chunks_exact(4).zip(output.chunks_exact_mut(4))
        {
            write_exact_pixel(source_pixel, dest_pixel, format);
        }
        return output;
    }

    let scale_x = source_width as f32 / target_width as f32;
    let scale_y = source_height as f32 / target_height as f32;
    let max_source_x = (source_width - 1) as f32;
    let max_source_y = (source_height - 1) as f32;

    for target_y in 0..target_height {
        let sample_y = ((target_y as f32 + 0.5) * scale_y - 0.5).clamp(0.0, max_source_y);
        let y_low = sample_y.floor() as u32;
        let y_high = (y_low + 1).min(source_height - 1);
        let weight_y = sample_y - y_low as f32;

        for target_x in 0..target_width {
            let sample_x = ((target_x as f32 + 0.5) * scale_x - 0.5).clamp(0.0, max_source_x);
            let x_low = sample_x.floor() as u32;
            let x_high = (x_low + 1).min(source_width - 1);
            let weight_x = sample_x - x_low as f32;

            let top_left = sample_premultiplied(source_rgba, source_width, x_low, y_low);
            let top_right = sample_premultiplied(source_rgba, source_width, x_high, y_low);
            let bottom_left = sample_premultiplied(source_rgba, source_width, x_low, y_high);
            let bottom_right = sample_premultiplied(source_rgba, source_width, x_high, y_high);

            let top = lerp_pixel(top_left, top_right, weight_x);
            let bottom = lerp_pixel(bottom_left, bottom_right, weight_x);
            let premult = lerp_pixel(top, bottom, weight_y);

            let dest_index =
                ((target_y as usize) * (target_width as usize) + target_x as usize) * 4;
            write_premultiplied_pixel(premult, &mut output[dest_index..dest_index + 4], format);
        }
    }

    output
}

/// Rasterizes the best matching frame from `spec` into `(pixels, hot_x, hot_y)` at target physical dimensions.
pub fn rasterize_custom_cursor(
    spec: &CustomCursorSpec,
    target_width: u32,
    target_height: u32,
    format: CursorPixelFormat,
) -> Option<(Vec<u8>, u32, u32)> {
    let frame = spec.select_frame(target_width, target_height)?;
    let pixels = resample_rgba_to_format(
        &frame.rgba,
        frame.width,
        frame.height,
        target_width,
        target_height,
        format,
    );
    if pixels.is_empty() {
        return None;
    }
    let (hot_x, hot_y) = spec.scaled_hotspot(target_width, target_height);
    Some((pixels, hot_x, hot_y))
}

#[inline]
fn sample_premultiplied(rgba: &[u8], width: u32, x: u32, y: u32) -> [f32; 4] {
    let index = ((y as usize) * (width as usize) + x as usize) * 4;
    let alpha = rgba[index + 3] as f32 / 255.0;
    [
        (rgba[index] as f32 / 255.0) * alpha,
        (rgba[index + 1] as f32 / 255.0) * alpha,
        (rgba[index + 2] as f32 / 255.0) * alpha,
        alpha,
    ]
}

#[inline]
fn lerp_pixel(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let inv = 1.0 - t;
    [
        a[0] * inv + b[0] * t,
        a[1] * inv + b[1] * t,
        a[2] * inv + b[2] * t,
        a[3] * inv + b[3] * t,
    ]
}

#[inline]
fn write_exact_pixel(source: &[u8], dest: &mut [u8], format: CursorPixelFormat) {
    let r = source[0];
    let g = source[1];
    let b = source[2];
    let a = source[3];
    match format {
        CursorPixelFormat::StraightBgra8 => {
            dest[0] = b;
            dest[1] = g;
            dest[2] = r;
            dest[3] = a;
        }
        CursorPixelFormat::PremultipliedBgra8 => {
            let pr = ((u16::from(r) * u16::from(a) + 127) / 255) as u8;
            let pg = ((u16::from(g) * u16::from(a) + 127) / 255) as u8;
            let pb = ((u16::from(b) * u16::from(a) + 127) / 255) as u8;
            dest[0] = pb;
            dest[1] = pg;
            dest[2] = pr;
            dest[3] = a;
        }
        CursorPixelFormat::PremultipliedArgb8 => {
            let pr = ((u16::from(r) * u16::from(a) + 127) / 255) as u8;
            let pg = ((u16::from(g) * u16::from(a) + 127) / 255) as u8;
            let pb = ((u16::from(b) * u16::from(a) + 127) / 255) as u8;
            dest[0] = a;
            dest[1] = pr;
            dest[2] = pg;
            dest[3] = pb;
        }
    }
}

#[inline]
fn write_premultiplied_pixel(premult: [f32; 4], dest: &mut [u8], format: CursorPixelFormat) {
    let alpha = premult[3].clamp(0.0, 1.0);
    let alpha_u8 = (alpha * 255.0).round() as u8;
    match format {
        CursorPixelFormat::StraightBgra8 => {
            if alpha <= 1e-6 || alpha_u8 == 0 {
                dest.copy_from_slice(&[0, 0, 0, 0]);
                return;
            }
            let r = ((premult[0] / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = ((premult[1] / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
            let b = ((premult[2] / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
            dest[0] = b;
            dest[1] = g;
            dest[2] = r;
            dest[3] = alpha_u8;
        }
        CursorPixelFormat::PremultipliedBgra8 => {
            let r = ((premult[0].clamp(0.0, 1.0) * 255.0).round() as u8).min(alpha_u8);
            let g = ((premult[1].clamp(0.0, 1.0) * 255.0).round() as u8).min(alpha_u8);
            let b = ((premult[2].clamp(0.0, 1.0) * 255.0).round() as u8).min(alpha_u8);
            dest[0] = b;
            dest[1] = g;
            dest[2] = r;
            dest[3] = alpha_u8;
        }
        CursorPixelFormat::PremultipliedArgb8 => {
            let r = ((premult[0].clamp(0.0, 1.0) * 255.0).round() as u8).min(alpha_u8);
            let g = ((premult[1].clamp(0.0, 1.0) * 255.0).round() as u8).min(alpha_u8);
            let b = ((premult[2].clamp(0.0, 1.0) * 255.0).round() as u8).min(alpha_u8);
            dest[0] = alpha_u8;
            dest[1] = r;
            dest[2] = g;
            dest[3] = b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{point, px, size};
    use smallvec::smallvec;

    fn solid_spec(width: u32, height: u32, rgba: Vec<u8>) -> CustomCursorSpec {
        CustomCursorSpec {
            logical_size: size(px(32.0), px(32.0)),
            hotspot: point(px(16.0), px(8.0)),
            frames: smallvec![CustomCursorFrame {
                width,
                height,
                rgba: Arc::from(rgba),
            }],
            fallback: CursorStyle::Arrow,
        }
    }

    #[test]
    fn custom_cursor_id_uses_niche_optimization() {
        assert_eq!(std::mem::size_of::<CustomCursorId>(), 4);
        assert_eq!(std::mem::size_of::<Option<CustomCursorId>>(), 4);
    }

    #[test]
    fn validate_rejects_invalid_specs() {
        let mut spec = solid_spec(2, 2, vec![255; 16]);
        assert!(spec.validate().is_ok());

        spec.logical_size = size(px(0.0), px(32.0));
        assert!(spec.validate().is_err());

        spec.logical_size = size(px(32.0), px(32.0));
        spec.hotspot = point(px(33.0), px(0.0));
        assert!(spec.validate().is_err());

        spec.hotspot = point(px(16.0), px(8.0));
        spec.frames[0].rgba = Arc::from(vec![255; 12]);
        assert!(spec.validate().is_err());

        spec.frames.clear();
        assert!(spec.validate().is_err());
    }

    #[test]
    fn premultiplied_resample_prevents_dark_halo_fringe() {
        // 2x1: opaque white next to transparent black; resampled 1x1 must stay pure white at ~50% alpha.
        let src = [255, 255, 255, 255, 0, 0, 0, 0];
        let straight = resample_rgba_to_format(&src, 2, 1, 1, 1, CursorPixelFormat::StraightBgra8);
        assert_eq!(straight[0], 255);
        assert_eq!(straight[1], 255);
        assert_eq!(straight[2], 255);
        assert!((127..=128).contains(&straight[3]));

        let premult =
            resample_rgba_to_format(&src, 2, 1, 1, 1, CursorPixelFormat::PremultipliedBgra8);
        assert!(premult[0] <= premult[3]);
        assert!(premult[1] <= premult[3]);
        assert!(premult[2] <= premult[3]);
        assert!((127..=128).contains(&premult[3]));
    }

    #[test]
    fn scaled_hotspot_maps_logical_ratio_and_clamps() {
        let spec = solid_spec(64, 64, vec![255; 64 * 64 * 4]);
        assert_eq!(spec.scaled_hotspot(48, 48), (24, 12));
        assert_eq!(spec.scaled_hotspot(64, 64), (32, 16));
    }
}
