use anyhow::{Context as _, Result};
use gpui::{ActiveCursor, CursorStyle, CustomCursorId, CustomCursorSpec};
use gpui_util::collections::FxHashMap;
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSCursor, NSDeviceRGBColorSpace, NSImage, NSImageRep,
};
use objc2_foundation::{NSPoint, NSSize};
use std::ptr;

pub(crate) struct MacCustomCursor {
    pub(crate) cursor: Retained<NSCursor>,
    pub(crate) fallback: CursorStyle,
}

#[derive(Default)]
pub(crate) struct MacCursorRegistry {
    custom: FxHashMap<CustomCursorId, MacCustomCursor>,
    hidden_cursor: Option<Retained<NSCursor>>,
}

impl MacCursorRegistry {
    pub(crate) fn register(&mut self, id: CustomCursorId, spec: &CustomCursorSpec) -> Result<()> {
        let cursor = build_ns_cursor(spec)?;
        self.custom.insert(
            id,
            MacCustomCursor {
                cursor,
                fallback: spec.fallback,
            },
        );
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: CustomCursorId) -> Option<MacCustomCursor> {
        self.custom.remove(&id)
    }

    /// # Safety
    /// Must be called on the AppKit main thread.
    pub(crate) unsafe fn resolve_native_cursor(&mut self, cursor: ActiveCursor) -> *mut AnyObject {
        match cursor {
            ActiveCursor::System(style) => unsafe { crate::window::native_cursor(style) },
            ActiveCursor::Hidden => self.hidden_cursor_ptr(),
            ActiveCursor::Custom(id) => {
                if let Some(entry) = self.custom.get(&id) {
                    Retained::as_ptr(&entry.cursor)
                        .cast_mut()
                        .cast::<AnyObject>()
                } else {
                    unsafe { crate::window::native_cursor(CursorStyle::Arrow) }
                }
            }
        }
    }

    pub(crate) fn hidden_cursor_ptr(&mut self) -> *mut AnyObject {
        if self.hidden_cursor.is_none()
            && let Ok(cursor) = build_transparent_cursor()
        {
            self.hidden_cursor = Some(cursor);
        }
        if let Some(cursor) = &self.hidden_cursor {
            Retained::as_ptr(cursor).cast_mut().cast::<AnyObject>()
        } else {
            unsafe { crate::window::native_cursor(CursorStyle::Arrow) }
        }
    }

    pub(crate) fn identify_cursor_ptr(&self, current: *const AnyObject) -> Option<&'static str> {
        if let Some(hidden) = &self.hidden_cursor
            && ptr::eq(Retained::as_ptr(hidden).cast::<AnyObject>(), current)
        {
            return Some("hidden");
        }
        if self
            .custom
            .values()
            .any(|entry| ptr::eq(Retained::as_ptr(&entry.cursor).cast::<AnyObject>(), current))
        {
            return Some("custom");
        }
        None
    }
}

fn build_transparent_cursor() -> Result<Retained<NSCursor>> {
    autoreleasepool(|_| {
        let logical_size = NSSize::new(1.0, 1.0);
        let rep = build_bitmap_rep(1, 1, &[0, 0, 0, 0], logical_size)?;
        let image = NSImage::initWithSize(NSImage::alloc(), logical_size);
        let image_rep: &NSImageRep = &rep;
        image.addRepresentation(image_rep);
        Ok(NSCursor::initWithImage_hotSpot(
            NSCursor::alloc(),
            &image,
            NSPoint::new(0.0, 0.0),
        ))
    })
}

fn build_ns_cursor(spec: &CustomCursorSpec) -> Result<Retained<NSCursor>> {
    autoreleasepool(|_| {
        let logical_size = NSSize::new(
            f32::from(spec.logical_size.width) as f64,
            f32::from(spec.logical_size.height) as f64,
        );
        let image = NSImage::initWithSize(NSImage::alloc(), logical_size);
        for frame in &spec.frames {
            let rep = build_bitmap_rep(frame.width, frame.height, &frame.rgba, logical_size)?;
            let image_rep: &NSImageRep = &rep;
            image.addRepresentation(image_rep);
        }
        let hot_spot = NSPoint::new(
            f32::from(spec.hotspot.x) as f64,
            f32::from(spec.hotspot.y) as f64,
        );
        Ok(NSCursor::initWithImage_hotSpot(
            NSCursor::alloc(),
            &image,
            hot_spot,
        ))
    })
}

fn build_bitmap_rep(
    width: u32,
    height: u32,
    rgba: &[u8],
    logical_size: NSSize,
) -> Result<Retained<NSBitmapImageRep>> {
    let bytes_per_row = (width as isize)
        .checked_mul(4)
        .context("cursor bitmap row stride overflow")?;
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            ptr::null_mut(),
            width as isize,
            height as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            NSBitmapFormat::AlphaNonpremultiplied,
            bytes_per_row,
            32,
        )
    }
    .context("failed to allocate NSBitmapImageRep for custom cursor")?;
    let dest = rep.bitmapData();
    anyhow::ensure!(!dest.is_null(), "NSBitmapImageRep returned null bitmapData");
    unsafe {
        ptr::copy_nonoverlapping(rgba.as_ptr(), dest, rgba.len());
    }
    let image_rep: &NSImageRep = &rep;
    image_rep.setSize(logical_size);
    Ok(rep)
}
