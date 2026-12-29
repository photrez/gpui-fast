// Modified by Longbridge for gpui-fast.
//! Dynamic texture support for the DirectX renderer.
//!
//! The core's [`gpui::DynamicTexturePlatform`] contract arrives here with
//! tightly packed BGRA8 rows. Each texture is its own `ID3D11Texture2D` outside
//! the sprite atlas, so an in-place sub-region upload never disturbs the
//! glyphs and icons sharing an atlas texture. Sprites reference one through a
//! reserved [`AtlasTextureId`] range, which [`view`] resolves before the
//! renderer consults its atlas.
//!
//! D3D11 defers `UpdateSubresource` into the command stream and the stream is
//! submitted before the frame that samples the texture, so a sub-region write
//! never races the sampler.
//!
//! The table is process-wide rather than per renderer: every window shares the
//! same `DirectXDevices`, and a texture created for one window must be visible
//! to whichever renderer draws it. The device is replaced when the renderer
//! recovers from a lost device; textures are then recreated on their next
//! upload instead of being handed a stale pointer. While the platform is
//! headless the backend holds no device at all, so the device and the driver
//! can be released; the next renderer brings its device back.

use std::{any::Any, collections::HashMap, sync::Arc};

use anyhow::{Context as _, Result};
use gpui::{
    AtlasTextureId, Bounds, DevicePixels, DynamicTextureId, DynamicTexturePlatform, Size,
    set_dynamic_texture_platform,
};
use parking_lot::{Mutex, RwLock};
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
        ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D,
    },
    Dxgi::Common::*,
};

/// BGRA8, matching the scene's polychrome sprite format.
const BYTES_PER_PIXEL: u32 = 4;

struct ActiveGpu {
    device: ID3D11Device,
    device_context: ID3D11DeviceContext,
    generation: u64,
}

enum Entry {
    Upload {
        size: Size<DevicePixels>,
        /// `None` after a lost device: the size survives so the next upload can
        /// rebuild the texture, but the old GPU objects belong to a dead device.
        gpu: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    },
    ExternalGpu {
        view: ID3D11ShaderResourceView,
        generation: u64,
    },
}

struct DirectXDynamicTextures {
    /// Active renderer device and generation; replaced on device-lost recovery.
    gpu: RwLock<Option<ActiveGpu>>,
    textures: Mutex<HashMap<u32, Entry>>,
}

// The COM objects are only ever used under the locks above, and the immediate
// context is only touched from the window thread that uploads frames.
unsafe impl Send for DirectXDynamicTextures {}
unsafe impl Sync for DirectXDynamicTextures {}

static PLATFORM: RwLock<Option<Arc<DirectXDynamicTextures>>> = RwLock::new(None);

/// Installs the dynamic texture backend for `device` and `generation`.
pub(crate) fn init(device: &ID3D11Device, device_context: &ID3D11DeviceContext, generation: u64) {
    let mut platform = PLATFORM.write();
    match platform.as_ref() {
        Some(textures) => {
            let mut gpu = textures.gpu.write();
            if gpu.is_none() {
                *gpu = Some(ActiveGpu {
                    device: device.clone(),
                    device_context: device_context.clone(),
                    generation,
                });
            }
        }
        None => {
            let textures = Arc::new(DirectXDynamicTextures {
                gpu: RwLock::new(Some(ActiveGpu {
                    device: device.clone(),
                    device_context: device_context.clone(),
                    generation,
                })),
                textures: Mutex::new(HashMap::new()),
            });
            set_dynamic_texture_platform(textures.clone());
            *platform = Some(textures);
        }
    }
}

/// Lets go of the device when the platform goes headless, releasing all GPU views.
pub(crate) fn release_device() {
    let Some(platform) = PLATFORM.read().clone() else {
        return;
    };
    *platform.gpu.write() = None;
    platform.textures.lock().retain(|_, entry| match entry {
        Entry::Upload { gpu, .. } => {
            *gpu = None;
            true
        }
        Entry::ExternalGpu { .. } => false,
    });
}

/// Points the backend at the recreated device after recovery and drops dead GPU views.
pub(crate) fn handle_device_lost(
    device: &ID3D11Device,
    device_context: &ID3D11DeviceContext,
    generation: u64,
) {
    let Some(platform) = PLATFORM.read().clone() else {
        return;
    };
    *platform.gpu.write() = Some(ActiveGpu {
        device: device.clone(),
        device_context: device_context.clone(),
        generation,
    });
    platform.textures.lock().retain(|_, entry| match entry {
        Entry::Upload { gpu, .. } => {
            *gpu = None;
            true
        }
        Entry::ExternalGpu {
            generation: entry_generation,
            ..
        } => *entry_generation == generation,
    });
}

/// The view a sprite of this texture binds for the active device generation.
pub(crate) fn view(id: AtlasTextureId) -> Option<[Option<ID3D11ShaderResourceView>; 1]> {
    view_for_generation(id, 0)
}

/// The view a sprite of this texture binds, skipping external textures whose generation mismatches.
pub(crate) fn view_for_generation(
    id: AtlasTextureId,
    expected_generation: u64,
) -> Option<[Option<ID3D11ShaderResourceView>; 1]> {
    let platform = PLATFORM.read();
    let platform = platform.as_ref()?;
    platform.view_for_generation(id, expected_generation)
}

impl DirectXDynamicTextures {
    #[cfg(test)]
    fn new_for_device(
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
        generation: u64,
    ) -> Self {
        Self {
            gpu: RwLock::new(Some(ActiveGpu {
                device: device.clone(),
                device_context: device_context.clone(),
                generation,
            })),
            textures: Mutex::new(HashMap::new()),
        }
    }

    fn device(&self) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
        let guard = self.gpu.read();
        let active = guard
            .as_ref()
            .context("no DirectX device while the platform is headless")?;
        Ok((active.device.clone(), active.device_context.clone()))
    }

    fn active_generation(&self) -> Option<u64> {
        self.gpu.read().as_ref().map(|active| active.generation)
    }

    fn view_for_generation(
        &self,
        id: AtlasTextureId,
        expected_generation: u64,
    ) -> Option<[Option<ID3D11ShaderResourceView>; 1]> {
        let active_generation = self.active_generation();
        let textures = self.textures.lock();
        match textures.get(&id.index)? {
            Entry::Upload {
                gpu: Some((_, view)),
                ..
            } => Some([Some(view.clone())]),
            Entry::Upload { gpu: None, .. } => None,
            Entry::ExternalGpu { view, generation } => {
                let matches_active = active_generation == Some(*generation);
                let matches_expected =
                    expected_generation == 0 || *generation == expected_generation;
                (matches_active && matches_expected).then(|| [Some(view.clone())])
            }
        }
    }

    fn bind_external_gpu(
        &self,
        id: DynamicTextureId,
        texture: &dyn Any,
        generation: u64,
    ) -> Result<()> {
        let view = texture
            .downcast_ref::<ID3D11ShaderResourceView>()
            .context("expected ID3D11ShaderResourceView for D3D11 dynamic texture")?;
        let index = id.atlas_texture_id().index;
        if self.active_generation() == Some(generation) {
            self.textures.lock().insert(
                index,
                Entry::ExternalGpu {
                    view: view.clone(),
                    generation,
                },
            );
        } else {
            self.textures.lock().remove(&index);
        }
        Ok(())
    }

    #[cfg(test)]
    fn reset_device_for_test(
        &self,
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
        generation: u64,
    ) {
        *self.gpu.write() = Some(ActiveGpu {
            device: device.clone(),
            device_context: device_context.clone(),
            generation,
        });
        self.textures.lock().retain(|_, entry| match entry {
            Entry::Upload { gpu, .. } => {
                *gpu = None;
                true
            }
            Entry::ExternalGpu {
                generation: entry_generation,
                ..
            } => *entry_generation == generation,
        });
    }
}

impl DynamicTexturePlatform for DirectXDynamicTextures {
    fn create_texture(
        &self,
        id: DynamicTextureId,
        size: Size<DevicePixels>,
        bytes: &[u8],
    ) -> Result<()> {
        let (device, device_context) = self.device()?;
        let texture = create_texture_2d(&device, size)?;
        let bounds = Bounds {
            origin: gpui::point(DevicePixels(0), DevicePixels(0)),
            size,
        };
        upload(&device_context, &texture, size, bounds, bytes)?;
        let view = create_view(&device, &texture)?;
        self.textures.lock().insert(
            id.atlas_texture_id().index,
            Entry::Upload {
                size,
                gpu: Some((texture, view)),
            },
        );
        Ok(())
    }

    fn update_texture(
        &self,
        id: DynamicTextureId,
        bounds: Bounds<DevicePixels>,
        bytes: &[u8],
    ) -> Result<()> {
        let index = id.atlas_texture_id().index;
        let (device, device_context) = self.device()?;
        let mut textures = self.textures.lock();
        let entry = textures
            .get_mut(&index)
            .context("dynamic texture was not created")?;
        let Entry::Upload { size, gpu } = entry else {
            anyhow::bail!("cannot CPU-upload into an external GPU dynamic texture");
        };
        let size = *size;
        if gpu.is_none() {
            // The texture died with its device. Rebuild it empty and let this
            // upload paint the region it carries; the rest stays black until
            // the producer sends a full-frame update.
            let texture = create_texture_2d(&device, size)?;
            let view = create_view(&device, &texture)?;
            *gpu = Some((texture, view));
            log::warn!(
                "recreated {size:?} dynamic texture after a lost device; its contents are \
                 incomplete until the next full-frame upload"
            );
        }
        let (texture, _) = gpu.as_ref().expect("texture was just rebuilt");
        upload(&device_context, texture, size, bounds, bytes)
    }

    fn remove_texture(&self, id: DynamicTextureId) {
        self.textures.lock().remove(&id.atlas_texture_id().index);
    }

    fn register_gpu_texture(
        &self,
        id: DynamicTextureId,
        _size: Size<DevicePixels>,
        texture: &dyn Any,
        generation: u64,
    ) -> Result<()> {
        self.bind_external_gpu(id, texture, generation)
    }

    fn update_gpu_texture(
        &self,
        id: DynamicTextureId,
        _size: Size<DevicePixels>,
        texture: &dyn Any,
        generation: u64,
    ) -> Result<()> {
        self.bind_external_gpu(id, texture, generation)
    }
}

fn create_texture_2d(device: &ID3D11Device, size: Size<DevicePixels>) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.width.0.max(0) as u32,
        Height: size.height.0.max(0) as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    anyhow::ensure!(
        desc.Width > 0 && desc.Height > 0,
        "dynamic texture dimensions must be positive"
    );
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
        .context("creating a dynamic texture")?;
    texture.context("the device returned no dynamic texture")
}

fn create_view(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
) -> Result<ID3D11ShaderResourceView> {
    let mut view: Option<ID3D11ShaderResourceView> = None;
    unsafe { device.CreateShaderResourceView(texture, None, Some(&mut view)) }
        .context("creating a dynamic texture view")?;
    view.context("the device returned no dynamic texture view")
}

/// Copies packed rows into `bounds` of `texture`.
///
/// `UpdateSubresource` reads `row_pitch * height` bytes from `bytes` for the
/// box below, so a short slice would make the driver read past its end.
fn upload(
    device_context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    size: Size<DevicePixels>,
    bounds: Bounds<DevicePixels>,
    bytes: &[u8],
) -> Result<()> {
    anyhow::ensure!(
        bounds.origin.x.0 >= 0
            && bounds.origin.y.0 >= 0
            && bounds.size.width.0 > 0
            && bounds.size.height.0 > 0
            && bounds.origin.x.0 + bounds.size.width.0 <= size.width.0
            && bounds.origin.y.0 + bounds.size.height.0 <= size.height.0,
        "dynamic texture update is outside the texture"
    );
    let row_pitch = bounds.size.width.0 as u32 * BYTES_PER_PIXEL;
    let expected = row_pitch as usize * bounds.size.height.0 as usize;
    anyhow::ensure!(
        bytes.len() >= expected,
        "dynamic texture update is shorter than the region"
    );
    unsafe {
        device_context.UpdateSubresource(
            texture,
            0,
            Some(&D3D11_BOX {
                left: bounds.left().0 as u32,
                top: bounds.top().0 as u32,
                front: 0,
                right: bounds.right().0 as u32,
                bottom: bounds.bottom().0 as u32,
                back: 1,
            }),
            bytes.as_ptr() as _,
            row_pitch,
            0,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DirectXDynamicTextures, create_texture_2d, create_view};
    use gpui::{
        AtlasTextureId, AtlasTextureKind, DevicePixels, DynamicTextureId, DynamicTexturePlatform,
        LAYER_TILE_TEXTURE_BASE, Size, size,
    };
    use windows::Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
                ID3D11Device, ID3D11DeviceContext,
            },
        },
    };

    fn warp() -> (ID3D11Device, ID3D11DeviceContext) {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .expect("create WARP D3D11 device");
        (device.expect("device"), context.expect("context"))
    }

    fn dynamic_id(offset: u32) -> DynamicTextureId {
        DynamicTextureId::from_atlas_texture_id(AtlasTextureId {
            index: 0xE000_0000 + offset,
            kind: AtlasTextureKind::Polychrome,
        })
        .expect("valid dynamic texture id")
    }

    #[test]
    fn external_gpu_texture_resolves_for_matching_generation_and_skips_mismatch() {
        let (device, context) = warp();
        let backend = DirectXDynamicTextures::new_for_device(&device, &context, 7);
        let tex_size: Size<DevicePixels> = size(DevicePixels(16), DevicePixels(16));
        let texture = create_texture_2d(&device, tex_size).expect("texture");
        let view = create_view(&device, &texture).expect("view");
        let id = dynamic_id(42);

        backend
            .register_gpu_texture(id, tex_size, &view, 7)
            .expect("register external gpu texture");

        assert!(backend.view_for_generation(id.atlas_texture_id(), 7).is_some());
        assert!(backend.view_for_generation(id.atlas_texture_id(), 8).is_none());

        // Stale registration drops the previous binding rather than retaining a dead view.
        backend
            .update_gpu_texture(id, tex_size, &view, 6)
            .expect("stale update succeeds by dropping binding");
        assert!(backend.view_for_generation(id.atlas_texture_id(), 7).is_none());
    }

    #[test]
    fn external_gpu_texture_drops_on_device_lost_and_recovers_on_new_generation() {
        let (device_one, context_one) = warp();
        let backend = DirectXDynamicTextures::new_for_device(&device_one, &context_one, 1);
        let tex_size = size(DevicePixels(8), DevicePixels(8));
        let texture_one = create_texture_2d(&device_one, tex_size).expect("texture 1");
        let view_one = create_view(&device_one, &texture_one).expect("view 1");
        let id = dynamic_id(101);

        backend
            .register_gpu_texture(id, tex_size, &view_one, 1)
            .expect("register gen 1");
        assert!(backend.view_for_generation(id.atlas_texture_id(), 1).is_some());

        let (device_two, context_two) = warp();
        backend.reset_device_for_test(&device_two, &context_two, 2);
        assert!(backend.view_for_generation(id.atlas_texture_id(), 2).is_none());
        assert!(backend.view_for_generation(id.atlas_texture_id(), 1).is_none());

        let texture_two = create_texture_2d(&device_two, tex_size).expect("texture 2");
        let view_two = create_view(&device_two, &texture_two).expect("view 2");
        backend
            .update_gpu_texture(id, tex_size, &view_two, 2)
            .expect("rebind gen 2");
        assert!(backend.view_for_generation(id.atlas_texture_id(), 2).is_some());
    }

    #[test]
    fn dynamic_texture_ids_never_collide_with_layer_tile_range() {
        let id = dynamic_id(0);
        let atlas_id = id.atlas_texture_id();
        assert!(atlas_id.index < LAYER_TILE_TEXTURE_BASE);
        assert!(gpui::decode_layer_tile(atlas_id, gpui::TileId(0)).is_none());
    }
}
