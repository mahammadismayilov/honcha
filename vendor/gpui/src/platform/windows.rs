mod clipboard;
mod destination_list;
mod direct_write;
mod directx_atlas;
mod directx_devices;
mod directx_renderer;
mod dispatcher;
mod display;
mod events;
mod keyboard;
mod platform;
mod system_settings;
mod util;
mod vsync;
mod window;
mod wrapper;

pub(crate) use clipboard::*;
pub(crate) use destination_list::*;
pub(crate) use direct_write::*;
pub(crate) use directx_atlas::*;
pub(crate) use directx_devices::*;
pub(crate) use directx_renderer::*;
pub(crate) use dispatcher::*;
pub(crate) use display::*;
pub(crate) use events::*;
pub(crate) use keyboard::*;
pub(crate) use platform::*;
pub(crate) use system_settings::*;
pub(crate) use util::*;
pub(crate) use vsync::*;
pub(crate) use window::*;
pub(crate) use wrapper::*;

pub(crate) use windows::Win32::Foundation::HWND;

#[cfg(feature = "screen-capture")]
pub(crate) type PlatformScreenCaptureFrame = scap::frame::Frame;
#[cfg(not(feature = "screen-capture"))]
pub(crate) type PlatformScreenCaptureFrame = ();

/// Exercise the production Windows initialization and shader paths without a UI.
pub(crate) fn validate_windows_graphics_impl() -> anyhow::Result<()> {
    use anyhow::Context as _;
    use directx_renderer::shader_resources::{RawShaderBytes, ShaderModule, ShaderTarget};
    use windows::{
        Win32::{
            Graphics::DirectWrite::{
                DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory5,
                IDWriteRenderingParams1,
            },
            System::Ole::{OleInitialize, OleUninitialize},
        },
        core::Interface as _,
    };

    unsafe { OleInitialize(None) }.context("Initializing Windows OLE apartment")?;
    struct OleApartment;
    impl Drop for OleApartment {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _apartment = OleApartment;

    let devices = DirectXDevices::new().context("Creating GPUI Direct3D devices")?;
    let _text_system =
        DirectWriteTextSystem::new(&devices).context("Creating GPUI DirectWrite text system")?;

    // The window renderer additionally uses DirectWrite rendering parameters.
    unsafe {
        let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .context("Creating DirectWrite factory for rendering parameters")?;
        let _: IDWriteRenderingParams1 = factory
            .CreateRenderingParams()
            .context("Creating DirectWrite rendering parameters")?
            .cast()
            .context("Querying DirectWrite rendering parameters interface")?;
    }

    let modules = [
        ShaderModule::Quad,
        ShaderModule::Shadow,
        ShaderModule::Underline,
        ShaderModule::PathRasterization,
        ShaderModule::PathSprite,
        ShaderModule::MonochromeSprite,
        ShaderModule::PolychromeSprite,
        ShaderModule::EmojiRasterization,
    ];
    for module in modules {
        for target in [ShaderTarget::Vertex, ShaderTarget::Fragment] {
            let bytes = RawShaderBytes::new(module, target)
                .with_context(|| format!("Loading {module:?} {target:?} shader"))?;
            let cached = RawShaderBytes::new(module, target)?;
            anyhow::ensure!(
                std::ptr::eq(bytes.as_bytes(), cached.as_bytes()),
                "Shader cache did not reuse {module:?} {target:?} bytecode"
            );
            unsafe {
                match target {
                    ShaderTarget::Vertex => {
                        let mut shader = None;
                        devices
                            .device
                            .CreateVertexShader(bytes.as_bytes(), None, Some(&mut shader))
                            .with_context(|| format!("Creating {module:?} vertex shader"))?;
                        shader.context("Direct3D returned no vertex shader")?;
                    }
                    ShaderTarget::Fragment => {
                        let mut shader = None;
                        devices
                            .device
                            .CreatePixelShader(bytes.as_bytes(), None, Some(&mut shader))
                            .with_context(|| format!("Creating {module:?} pixel shader"))?;
                        shader.context("Direct3D returned no pixel shader")?;
                    }
                }
            }
        }
    }
    Ok(())
}
