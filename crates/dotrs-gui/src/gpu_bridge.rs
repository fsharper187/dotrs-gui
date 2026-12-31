use dotrs_gpu::{SurfaceDescriptor, SurfaceHandle};
use dotrs_gui_pal::RawSurfaceToken;

use crate::error::{GuiError, GuiErrorKind, GuiResult};

/// `dotrs-gui-pal` の `RawSurfaceToken` を検証済み `dotrs_gpu::SurfaceHandle` へ変換します。
pub fn try_surface_handle_from_token(token: RawSurfaceToken) -> GuiResult<SurfaceHandle> {
    let handle = match token {
        RawSurfaceToken::Win32 { hinstance, hwnd } => SurfaceHandle::Win32 { hinstance, hwnd },
        RawSurfaceToken::Xcb { connection, window } => SurfaceHandle::Xcb { connection, window },
        RawSurfaceToken::Wayland { display, surface } => {
            SurfaceHandle::Wayland { display, surface }
        }
        RawSurfaceToken::Headless => SurfaceHandle::Headless,
        RawSurfaceToken::BareMetal {
            display_id,
            framebuffer_token,
        } => {
            if framebuffer_token == 0 {
                return Err(GuiError::from_static(
                    GuiErrorKind::GpuError,
                    "BareMetal の framebuffer_token が 0 のためサーフェスを構築できません。",
                ));
            }
            SurfaceHandle::BareMetal {
                display_id,
                framebuffer_token,
            }
        }
    };
    handle.validate()?;
    Ok(handle)
}

/// `RawSurfaceToken` から検証済み `dotrs_gpu::SurfaceDescriptor` を構築します。
pub fn try_surface_descriptor_from_token(token: RawSurfaceToken) -> GuiResult<SurfaceDescriptor> {
    let handle = try_surface_handle_from_token(token)?;
    Ok(SurfaceDescriptor::new(handle))
}
