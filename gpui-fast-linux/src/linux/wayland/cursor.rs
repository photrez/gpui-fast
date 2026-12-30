use super::WaylandClientStatePtr;
use crate::linux::Globals;
use crate::linux::{DEFAULT_CURSOR_ICON_NAME, log_cursor_icon_warning};
use anyhow::{Context as _, Result, anyhow};
use gpui::{
    CursorStyle, CustomCursorId, CustomCursorSpec,
    custom_cursor::{CursorPixelFormat, rasterize_custom_cursor},
};
use gpui_util::ResultExt;
use gpui_util::collections::FxHashMap;
use memmap2::MmapMut;
use std::fs::File;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};

use wayland_client::backend::ObjectId;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_cursor::{CursorImageBuffer, CursorTheme};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

const DEFAULT_WAYLAND_CURSOR_SIZE: u32 = 24;
const MIN_WAYLAND_CURSOR_SIZE: u32 = 16;
const MAX_WAYLAND_CURSOR_SIZE: u32 = 128;
const MAX_WAYLAND_CURSOR_BUFFER_PX: u32 = 256;

static SHM_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) fn initial_cursor_size() -> u32 {
    std::env::var("XCURSOR_SIZE")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|&size| size > 0)
        .map(|size| size.clamp(MIN_WAYLAND_CURSOR_SIZE, MAX_WAYLAND_CURSOR_SIZE))
        .unwrap_or(DEFAULT_WAYLAND_CURSOR_SIZE)
}

struct CachedCustomBuffer {
    buffer: WlBuffer,
    pool: WlShmPool,
    _mmap: MmapMut,
    in_use: bool,
}

struct RetiredCustomBuffer {
    buffer: WlBuffer,
    pool: WlShmPool,
    _mmap: MmapMut,
}

pub(crate) struct Cursor {
    loaded_theme: Option<LoadedTheme>,
    size: u32,
    scaled_size: u32,
    surface: WlSurface,
    custom_surface: WlSurface,
    custom_viewport: Option<WpViewport>,
    custom_specs: FxHashMap<CustomCursorId, CustomCursorSpec>,
    custom_buffers: FxHashMap<(CustomCursorId, u32, u32), CachedCustomBuffer>,
    retired_buffers: FxHashMap<ObjectId, RetiredCustomBuffer>,
    active_custom_buffer: Option<ObjectId>,
    shm: WlShm,
    connection: Connection,
}

pub(crate) struct LoadedTheme {
    theme: CursorTheme,
    name: Option<String>,
    scaled_size: u32,
}

impl Drop for Cursor {
    fn drop(&mut self) {
        self.loaded_theme.take();
        for (_, entry) in self.custom_buffers.drain() {
            entry.buffer.destroy();
            entry.pool.destroy();
        }
        for (_, entry) in self.retired_buffers.drain() {
            entry.buffer.destroy();
            entry.pool.destroy();
        }
        if let Some(viewport) = self.custom_viewport.take() {
            viewport.destroy();
        }
        self.custom_surface.destroy();
        self.surface.destroy();
    }
}

impl Cursor {
    pub(super) fn new(connection: &Connection, globals: &Globals, size: u32) -> Self {
        let custom_surface = globals.compositor.create_surface(&globals.qh, ());
        let custom_viewport = globals
            .viewporter
            .as_ref()
            .map(|viewporter| viewporter.get_viewport(&custom_surface, &globals.qh, ()));
        let mut this = Self {
            loaded_theme: None,
            size,
            scaled_size: size,
            surface: globals.compositor.create_surface(&globals.qh, ()),
            custom_surface,
            custom_viewport,
            custom_specs: FxHashMap::default(),
            custom_buffers: FxHashMap::default(),
            retired_buffers: FxHashMap::default(),
            active_custom_buffer: None,
            shm: globals.shm.clone(),
            connection: connection.clone(),
        };
        this.set_theme_internal(None);
        this
    }

    pub(super) fn register_custom(&mut self, id: CustomCursorId, spec: CustomCursorSpec) {
        self.custom_specs.insert(id, spec);
    }

    pub(super) fn unregister_custom(&mut self, id: CustomCursorId) -> Option<CursorStyle> {
        let fallback = self.custom_specs.remove(&id).map(|spec| spec.fallback);
        let keys: Vec<_> = self
            .custom_buffers
            .keys()
            .copied()
            .filter(|&(cached_id, _, _)| cached_id == id)
            .collect();
        for key in keys {
            if let Some(entry) = self.custom_buffers.remove(&key) {
                self.retire_or_destroy_buffer(entry);
            }
        }
        fallback
    }

    pub(super) fn custom_fallback(&self, id: CustomCursorId) -> CursorStyle {
        self.custom_specs
            .get(&id)
            .map_or(CursorStyle::Arrow, |spec| spec.fallback)
    }

    pub(super) fn on_buffer_released(&mut self, buffer_id: &ObjectId) {
        if let Some(retired) = self.retired_buffers.remove(buffer_id) {
            retired.buffer.destroy();
            retired.pool.destroy();
            return;
        }
        for entry in self.custom_buffers.values_mut() {
            if entry.buffer.id() == *buffer_id {
                entry.in_use = false;
                break;
            }
        }
        if self.active_custom_buffer.as_ref() == Some(buffer_id) {
            self.active_custom_buffer = None;
        }
    }

    fn retire_or_destroy_buffer(&mut self, entry: CachedCustomBuffer) {
        let id = entry.buffer.id();
        if entry.in_use || self.active_custom_buffer.as_ref() == Some(&id) {
            self.retired_buffers.insert(
                id,
                RetiredCustomBuffer {
                    buffer: entry.buffer,
                    pool: entry.pool,
                    _mmap: entry._mmap,
                },
            );
        } else {
            entry.buffer.destroy();
            entry.pool.destroy();
        }
    }

    fn set_theme_internal(&mut self, theme_name: Option<String>) {
        if let Some(loaded_theme) = self.loaded_theme.as_ref()
            && loaded_theme.name == theme_name
            && loaded_theme.scaled_size == self.scaled_size
        {
            return;
        }
        let result = if let Some(theme_name) = theme_name.as_ref() {
            CursorTheme::load_from_name(
                &self.connection,
                self.shm.clone(),
                theme_name,
                self.scaled_size,
            )
        } else {
            CursorTheme::load(&self.connection, self.shm.clone(), self.scaled_size)
        };
        if let Some(theme) = result
            .context("Wayland: Failed to load cursor theme")
            .log_err()
        {
            self.loaded_theme = Some(LoadedTheme {
                theme,
                name: theme_name,
                scaled_size: self.scaled_size,
            });
        }
    }

    pub(super) fn set_theme(&mut self, theme_name: String) {
        self.set_theme_internal(Some(theme_name));
    }

    fn set_scaled_size(&mut self, scaled_size: u32) {
        self.scaled_size = scaled_size;
        let theme_name = self
            .loaded_theme
            .as_ref()
            .and_then(|loaded_theme| loaded_theme.name.clone());
        self.set_theme_internal(theme_name);
    }

    pub(super) fn set_size(&mut self, size: u32) {
        let clamped = size.clamp(MIN_WAYLAND_CURSOR_SIZE, MAX_WAYLAND_CURSOR_SIZE);
        self.size = clamped;
        self.set_scaled_size(clamped);
    }

    pub(super) fn set_custom(
        &mut self,
        wl_pointer: &WlPointer,
        serial_id: u32,
        id: CustomCursorId,
        scale: f32,
        qh: &QueueHandle<WaylandClientStatePtr>,
    ) -> bool {
        let Some(spec) = self.custom_specs.get(&id).cloned() else {
            return false;
        };

        let size_ratio = (self.size as f32 / DEFAULT_WAYLAND_CURSOR_SIZE as f32).clamp(0.5, 4.0);
        let logical_width = (f32::from(spec.logical_size.width) * size_ratio)
            .round()
            .clamp(
                MIN_WAYLAND_CURSOR_SIZE as f32,
                MAX_WAYLAND_CURSOR_SIZE as f32,
            ) as i32;
        let logical_height = (f32::from(spec.logical_size.height) * size_ratio)
            .round()
            .clamp(
                MIN_WAYLAND_CURSOR_SIZE as f32,
                MAX_WAYLAND_CURSOR_SIZE as f32,
            ) as i32;

        let effective_scale = scale.max(1.0);
        let is_fractional = (effective_scale - effective_scale.round()).abs() > 0.001;
        let (phys_width, phys_height, buffer_scale, uses_viewport) =
            if self.custom_viewport.is_some() && is_fractional {
                let width = (logical_width as f32 * effective_scale).round().clamp(
                    MIN_WAYLAND_CURSOR_SIZE as f32,
                    MAX_WAYLAND_CURSOR_BUFFER_PX as f32,
                ) as u32;
                let height = (logical_height as f32 * effective_scale).round().clamp(
                    MIN_WAYLAND_CURSOR_SIZE as f32,
                    MAX_WAYLAND_CURSOR_BUFFER_PX as f32,
                ) as u32;
                (width, height, 1i32, true)
            } else {
                let int_scale = effective_scale.ceil().max(1.0) as u32;
                let width = (logical_width as u32)
                    .saturating_mul(int_scale)
                    .clamp(MIN_WAYLAND_CURSOR_SIZE, MAX_WAYLAND_CURSOR_BUFFER_PX);
                let height = (logical_height as u32)
                    .saturating_mul(int_scale)
                    .clamp(MIN_WAYLAND_CURSOR_SIZE, MAX_WAYLAND_CURSOR_BUFFER_PX);
                let applied_scale = (width / (logical_width as u32).max(1)).max(1) as i32;
                (width, height, applied_scale, false)
            };

        let key = (id, phys_width, phys_height);
        if !self.custom_buffers.contains_key(&key) {
            let Some((pixels, _, _)) = rasterize_custom_cursor(
                &spec,
                phys_width,
                phys_height,
                CursorPixelFormat::PremultipliedBgra8,
            ) else {
                return false;
            };
            let Some(cached) =
                create_shm_cursor_buffer(&self.shm, &pixels, phys_width, phys_height, qh)
                    .context("Wayland: failed to allocate shm buffer for custom cursor")
                    .log_err()
            else {
                return false;
            };
            self.custom_buffers.insert(key, cached);
        }

        let Some(entry) = self.custom_buffers.get_mut(&key) else {
            return false;
        };

        let spec_logical_w = f32::from(spec.logical_size.width).max(f32::EPSILON);
        let spec_logical_h = f32::from(spec.logical_size.height).max(f32::EPSILON);
        let hot_x_logical = ((f32::from(spec.hotspot.x) / spec_logical_w) * logical_width as f32)
            .round()
            .clamp(0.0, (logical_width - 1).max(0) as f32) as i32;
        let hot_y_logical = ((f32::from(spec.hotspot.y) / spec_logical_h) * logical_height as f32)
            .round()
            .clamp(0.0, (logical_height - 1).max(0) as f32) as i32;

        if uses_viewport {
            self.custom_surface.set_buffer_scale(1);
            if let Some(viewport) = &self.custom_viewport {
                viewport.set_destination(logical_width, logical_height);
            }
        } else {
            if let Some(viewport) = &self.custom_viewport {
                viewport.set_destination(-1, -1);
            }
            self.custom_surface.set_buffer_scale(buffer_scale);
        }

        entry.in_use = true;
        self.active_custom_buffer = Some(entry.buffer.id());
        wl_pointer.set_cursor(
            serial_id,
            Some(&self.custom_surface),
            hot_x_logical,
            hot_y_logical,
        );
        self.custom_surface.attach(Some(&entry.buffer), 0, 0);
        self.custom_surface
            .damage(0, 0, logical_width, logical_height);
        self.custom_surface.commit();
        true
    }

    pub(super) fn set_icon(
        &mut self,
        wl_pointer: &WlPointer,
        serial_id: u32,
        cursor_icon_names: &[&str],
        scale: i32,
    ) {
        self.set_scaled_size(self.size * scale as u32);

        let Some(loaded_theme) = &mut self.loaded_theme else {
            log::warn!("Wayland: Unable to load cursor themes");
            return;
        };
        let theme = &mut loaded_theme.theme;

        let buffer: &CursorImageBuffer;
        'outer: {
            for cursor_icon_name in cursor_icon_names {
                if let Some(cursor) = theme.get_cursor(cursor_icon_name) {
                    buffer = &cursor[0];
                    break 'outer;
                }
            }

            if let Some(cursor) = theme.get_cursor(DEFAULT_CURSOR_ICON_NAME) {
                buffer = &cursor[0];
                log_cursor_icon_warning(anyhow!(
                    "wayland: Unable to get cursor icon {:?}. \
                    Using default cursor icon: '{}'",
                    cursor_icon_names,
                    DEFAULT_CURSOR_ICON_NAME
                ));
            } else {
                log_cursor_icon_warning(anyhow!(
                    "wayland: Unable to fallback on default cursor icon '{}' for theme '{}'",
                    DEFAULT_CURSOR_ICON_NAME,
                    loaded_theme.name.as_deref().unwrap_or("default")
                ));
                return;
            }
        }

        let (width, height) = buffer.dimensions();
        let (hot_x, hot_y) = buffer.hotspot();

        self.surface.set_buffer_scale(scale);

        wl_pointer.set_cursor(
            serial_id,
            Some(&self.surface),
            hot_x as i32 / scale,
            hot_y as i32 / scale,
        );

        self.surface.attach(Some(buffer), 0, 0);
        self.surface.damage(0, 0, width as i32, height as i32);
        self.surface.commit();
    }
}

fn create_shm_cursor_buffer(
    shm: &WlShm,
    premult_bgra: &[u8],
    width: u32,
    height: u32,
    qh: &QueueHandle<WaylandClientStatePtr>,
) -> Result<CachedCustomBuffer> {
    let byte_len = premult_bgra.len();
    anyhow::ensure!(byte_len > 0 && byte_len <= i32::MAX as usize);
    let file = create_shm_file(byte_len)?;
    let mut mmap = unsafe { MmapMut::map_mut(&file)? };
    mmap.copy_from_slice(premult_bgra);

    let pool = shm.create_pool(file.as_fd(), byte_len as i32, qh, ());
    let stride = (width as i32)
        .checked_mul(4)
        .context("Wayland cursor stride overflow")?;
    let buffer = pool.create_buffer(
        0,
        width as i32,
        height as i32,
        stride,
        wl_shm::Format::Argb8888,
        qh,
        (),
    );
    Ok(CachedCustomBuffer {
        buffer,
        pool,
        _mmap: mmap,
        in_use: false,
    })
}

fn create_shm_file(byte_len: usize) -> Result<File> {
    let fd = create_anonymous_shm_fd()?;
    let result = unsafe { libc::ftruncate(fd, byte_len as libc::off_t) };
    if result != 0 {
        let err = std::io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(err.into());
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    Ok(File::from(owned))
}

fn create_anonymous_shm_fd() -> Result<libc::c_int> {
    #[cfg(target_os = "linux")]
    {
        let fd = unsafe {
            libc::memfd_create(
                c"gpui-custom-cursor".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if fd >= 0 {
            return Ok(fd);
        }
    }

    let seq = SHM_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("/gpui-cursor-{}-{seq}\0", std::process::id());
    let name_ptr = name.as_ptr().cast::<libc::c_char>();
    let fd =
        unsafe { libc::shm_open(name_ptr, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    unsafe {
        libc::shm_unlink(name_ptr);
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    Ok(fd)
}
