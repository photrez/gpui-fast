// Modified by Longbridge for gpui-fast.
#![cfg(target_os = "windows")]

mod clipboard;
mod custom_cursor;
mod destination_list;
mod dialog;
mod direct_manipulation;
mod direct_write;
mod dispatcher;
mod display;
mod events;
mod fast;
mod graphics;
mod keyboard;
mod platform;
mod system_notifications;
mod system_settings;
mod util;
mod vsync;
mod window;
mod wrapper;

pub(crate) use clipboard::*;
pub(crate) use custom_cursor::*;
pub(crate) use destination_list::*;
pub(crate) use direct_write::*;
pub(crate) use dispatcher::*;
pub(crate) use display::*;
pub(crate) use events::*;
pub(crate) use keyboard::*;
pub(crate) use platform::*;
pub(crate) use system_notifications::*;
pub(crate) use system_settings::*;
pub(crate) use util::*;
pub(crate) use vsync::*;
pub(crate) use window::*;
pub(crate) use wrapper::*;

pub use platform::WindowsPlatform;

#[doc(hidden)]
pub mod custom_cursor_test {
    use gpui::CustomCursorSpec;

    pub fn build_rt_cursor_dib(
        straight_bgra_top_down: &[u8],
        width: u32,
        height: u32,
        hot_x: u32,
        hot_y: u32,
    ) -> Option<Vec<u8>> {
        crate::custom_cursor::build_rt_cursor_dib(
            straight_bgra_top_down,
            width,
            height,
            hot_x,
            hot_y,
        )
    }

    pub fn create_and_destroy_hcursor(
        spec: &CustomCursorSpec,
        target_width: u32,
        target_height: u32,
    ) -> bool {
        let Some(handle) =
            crate::custom_cursor::create_hcursor_from_spec(spec, target_width, target_height)
        else {
            return false;
        };
        let valid = !handle.is_invalid();
        crate::custom_cursor::destroy_cursors(vec![handle]);
        valid
    }
}

// `cfg(test)` here doesn't build `gpui_renderer_d3d11`'s headless renderer; only its features do.
#[cfg(all(feature = "d3d11", feature = "headless-renderer"))]
pub use gpui_renderer_d3d11::D3D11HeadlessRenderer;

/// Returns a new DirectWrite text system, without a [`WindowsPlatform`].
///
/// A headless [`WindowsPlatform`] shapes no text, so code that needs real text shaping without a
/// window, such as tests and benchmarks, builds the text system directly.
pub fn text_system() -> anyhow::Result<std::sync::Arc<dyn gpui::PlatformTextSystem>> {
    Ok(std::sync::Arc::new(DirectWriteTextSystem::new()?))
}

pub(crate) use windows::Win32::Foundation::HWND;
