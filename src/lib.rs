//! Original, application-independent components built directly on GPUI.
//!
//! Components own their visuals and semantics. GPUI owns layout, input dispatch,
//! text shaping and platform integration; no other component library is linked.

#![doc = include_str!("../README.md")]

pub mod components;
pub mod material;
pub mod theme;
pub mod window;
pub use window::{WindowConfig, WindowRoot, WindowRootHandleExt};

mod element;
mod interaction;
mod root;
mod text;

#[cfg(feature = "gallery")]
pub mod gallery;
#[cfg(feature = "platform")]
pub mod platform;
#[cfg(feature = "test-support")]
pub mod test_support;

/// GPUI types, traits and macros share the component library's engine identity.
pub use gpui;
pub use interaction::overlay;
pub use root::{Root, init};

/// Register embedded or runtime font bytes (TTF/OTF) into the shared GPUI text system.
pub fn register_fonts<I>(cx: &gpui::App, fonts: I) -> gpui::Result<()>
where
    I: IntoIterator<Item = std::borrow::Cow<'static, [u8]>>,
{
    cx.text_system().add_fonts(fonts.into_iter().collect())
}

pub mod prelude {
    pub use crate::components::*;
    pub use crate::material::{
        BackdropImage, ImageFit, ImagePlacement, ImagePlane, ImagePrepOptions, Material,
        PreparationError, PreparedImage, SceneBackdrop,
    };
    pub use crate::overlay::{
        FocusRestore, OverlayAlign, OverlayPlacement, OverlaySide, ResolvedOverlay,
        SubmenuCorridor, is_in_submenu_corridor, resolve_overlay_bounds,
    };
    pub use crate::theme::{Appearance, Density, FrostedMaterial, Preferences, Theme, ThemeScope};
    pub use crate::window::*;
    pub use crate::{Root, init, register_fonts};
    pub use gpui::prelude::*;
}
