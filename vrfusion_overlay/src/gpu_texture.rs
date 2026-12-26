use std::collections::HashMap;
use std::ffi::c_void;
use windows::core::{Error, Interface, Result};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;
const DXGI_ERROR_DEVICE_HUNG: i32 = 0x887A_0006u32 as i32;
const DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007u32 as i32;
const DXGI_ERROR_DRIVER_INTERNAL_ERROR: i32 = 0x887A_0020u32 as i32;

pub(super) fn is_device_removed_hr(code: i32) -> bool {
    matches!(
        code,
        DXGI_ERROR_DEVICE_REMOVED
            | DXGI_ERROR_DEVICE_HUNG
            | DXGI_ERROR_DEVICE_RESET
            | DXGI_ERROR_DRIVER_INTERNAL_ERROR
    )
}

struct Surface {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
}

// SetOverlayRaw allocates a fresh SteamVR IPC memory block on every call.
// Keep one D3D11 resource per overlay and upload pixels into that resource.
// No raw IPC fallback: that would recreate the observed 201-block exhaustion.
pub(super) struct GpuTextures {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    surfaces: HashMap<u64, Surface>,
}

impl GpuTextures {
    pub(super) fn new() -> Result<Self> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        Ok(Self {
            device: device.ok_or_else(Error::from_win32)?,
            context: context.ok_or_else(Error::from_win32)?,
            surfaces: HashMap::new(),
        })
    }

    pub(super) fn update(&mut self, handle: u64, rgba: &[u8], width: u32, height: u32) -> Result<*mut c_void> {
        if width == 0 || height == 0 || (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)) != Some(rgba.len()) {
            return Err(Error::from_hresult(windows::core::HRESULT(0x80070057u32 as i32)));
        }
        let recreate = self.surfaces.get(&handle).is_none_or(|s| s.width != width || s.height != height);
        if recreate {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32 | D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut texture = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture))?; }
            self.surfaces.insert(handle, Surface {
                texture: texture.ok_or_else(Error::from_win32)?,
                width, height,
            });
        }
        let surface = &self.surfaces[&handle];
        unsafe {
            self.context.UpdateSubresource(&surface.texture, 0, None, rgba.as_ptr().cast(), width * 4, 0);
            self.context.Flush();
            self.device.GetDeviceRemovedReason()?;
        }
        Ok(surface.texture.as_raw())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a Windows hardware D3D11 adapter"]
    fn real_gpu_reuses_bounded_number_of_resources() {
        let mut gpu = GpuTextures::new().expect("D3D11 GPU");
        let mut frame = vec![0u8; 320 * 260 * 4];
        let first = gpu.update(1, &frame, 320, 260).unwrap();
        for n in 0..500 {
            frame[0] = n as u8;
            assert_eq!(gpu.update(1, &frame, 320, 260).unwrap(), first);
        }
        assert_eq!(gpu.surfaces.len(), 1);
        assert!(gpu.update(1, &frame[..3], 320, 260).is_err());
    }

    #[test]
    fn detects_dxgi_device_removed_codes() {
        assert!(is_device_removed_hr(DXGI_ERROR_DEVICE_REMOVED));
        assert!(is_device_removed_hr(DXGI_ERROR_DEVICE_HUNG));
        assert!(is_device_removed_hr(DXGI_ERROR_DEVICE_RESET));
        assert!(is_device_removed_hr(DXGI_ERROR_DRIVER_INTERNAL_ERROR));
        assert!(!is_device_removed_hr(0));
        assert!(!is_device_removed_hr(0x8007_0057u32 as i32));
    }
}
