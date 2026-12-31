//! Yuna's side of Wayland, the server's.
//!
//! Two parts, until the second takes the place of the library under the first
//! ([the plan](../../../docs/plan/m2.25-waylands-wire.md)): the types, the traits and the adaptor over
//! `wayland-server` that Yuna's protocol modules use; and Yuna's own side of the connection, which no
//! program uses yet ([the rule](../../../docs/rules/independence.md)):
//!
//! - [`wire`]: the messages of each client, read and written, with its objects, its descriptors and
//!   its buffers;
//! - [`protocol`]: the protocols that it speaks, written from their official descriptions;
//! - [`listening`]: the socket where clients come.
//!
//! Yuna's server-side Wayland types, per-protocol dispatch traits, and the single adaptor over
//! `wayland-server`.
//!
//! # What it promises
//!
//! - **Protocol modules name only this crate's types**: [`ClientId`], [`ObjectId`],
//!   [`ObjectHandle`], [`NewObject`], [`Serial`], [`ProtocolError`], and each protocol's requests,
//!   events, errors and value types. None names `wayland-server`, `wayland-protocols` or Smithay.
//! - **One small trait per protocol module**: each protocol defines its own trait (such as
//!   [`layer_shell::LayerShellDispatch`]) that the core implements, so no single trait becomes a
//!   shared `State`.
//! - **State lives in Yuna's store, by handle**: the adaptor attaches no state to `wayland-server`
//!   objects.
//! - **One adaptor**: `wayland_rs` is the only module that names `Dispatch`, `GlobalDispatch`,
//!   `New`, `DataInit` and `Resource`. When M2.25 switches to Yuna's own wire, only this crate
//!   changes underneath the protocol modules.
//!
//! # What it never does
//!
//! - Never holds compositor state or applies changes itself: it translates wire requests into
//!   typed requests, calls the core's trait, and sends the events or protocol errors the core asks
//!   for.
//! - Never uses `unsafe` code.

pub mod activation;
pub mod colour;
pub mod colour_representation;
pub mod drm_syncobj;
pub mod fractional_scale;
pub mod image_capture;
pub mod layer_shell;
pub mod linux_dmabuf;
pub mod listening;
pub mod output;
pub mod presentation;
pub mod protocol;
pub mod seat;
pub mod security_context;
pub mod session_lock;
mod types;
pub mod viewporter;
pub mod virtual_input;
mod wayland_rs;
pub mod wire;
pub mod wlr_screencopy;
pub mod xdg_decoration;
pub mod xdg_dialog;
pub mod xdg_foreign;
pub mod xdg_shell;

pub use types::{ClientId, NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};
pub use wayland_rs::{
    ClientWriter, Display, Global, create_activation_global, create_colour_global,
    create_colour_representation_global, create_cursor_shape_global, create_drm_syncobj_global,
    create_fractional_scale_global, create_image_capture_globals, create_layer_shell_global,
    create_linux_dmabuf_global, create_output_global, create_presentation_global,
    create_seat_global, create_security_context_global, create_session_lock_global,
    create_viewporter_global, create_virtual_keyboard_global, create_virtual_pointer_global,
    create_wlr_screencopy_global, create_xdg_decoration_global, create_xdg_dialog_global,
    create_xdg_foreign_globals, create_xdg_output_global, create_xdg_shell_global,
};

/// What each protocol's `delegate_…!` expands to; not part of the public interface, and no file of
/// `yuna` may name it (`scripts/crate-map.py`).
#[doc(hidden)]
pub mod __wayland_rs {
    pub use crate::wayland_rs::Adaptor;
    pub use wayland_protocols::ext::image_capture_source::v1::server::{
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    };
    pub use wayland_protocols::ext::image_copy_capture::v1::server::{
        ext_image_copy_capture_cursor_session_v1::ExtImageCopyCaptureCursorSessionV1,
        ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
        ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
    };
    pub use wayland_protocols::ext::session_lock::v1::server::{
        ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
        ext_session_lock_v1::ExtSessionLockV1,
    };
    pub use wayland_protocols::wp::color_management::v1::server::{
        wp_color_management_output_v1::WpColorManagementOutputV1,
        wp_color_management_surface_feedback_v1::WpColorManagementSurfaceFeedbackV1,
        wp_color_management_surface_v1::WpColorManagementSurfaceV1,
        wp_color_manager_v1::WpColorManagerV1,
        wp_image_description_creator_icc_v1::WpImageDescriptionCreatorIccV1,
        wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
        wp_image_description_info_v1::WpImageDescriptionInfoV1,
        wp_image_description_reference_v1::WpImageDescriptionReferenceV1,
        wp_image_description_v1::WpImageDescriptionV1,
    };
    pub use wayland_protocols::wp::color_representation::v1::server::{
        wp_color_representation_manager_v1::WpColorRepresentationManagerV1,
        wp_color_representation_surface_v1::WpColorRepresentationSurfaceV1,
    };
    pub use wayland_protocols::wp::cursor_shape::v1::server::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    };
    pub use wayland_protocols::wp::fractional_scale::v1::server::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::WpFractionalScaleV1,
    };
    pub use wayland_protocols::wp::linux_dmabuf::zv1::server::{
        zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    };
    pub use wayland_protocols::wp::linux_drm_syncobj::v1::server::{
        wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
        wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
        wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
    };
    pub use wayland_protocols::wp::presentation_time::server::{
        wp_presentation::WpPresentation, wp_presentation_feedback::WpPresentationFeedback,
    };
    pub use wayland_protocols::wp::security_context::v1::server::{
        wp_security_context_manager_v1::WpSecurityContextManagerV1,
        wp_security_context_v1::WpSecurityContextV1,
    };
    pub use wayland_protocols::wp::viewporter::server::{
        wp_viewport::WpViewport, wp_viewporter::WpViewporter,
    };
    pub use wayland_protocols::xdg::activation::v1::server::{
        xdg_activation_token_v1::XdgActivationTokenV1, xdg_activation_v1::XdgActivationV1,
    };
    pub use wayland_protocols::xdg::decoration::zv1::server::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
    };
    pub use wayland_protocols::xdg::dialog::v1::server::{
        xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1,
    };
    pub use wayland_protocols::xdg::foreign::zv2::server::{
        zxdg_exported_v2::ZxdgExportedV2, zxdg_exporter_v2::ZxdgExporterV2,
        zxdg_imported_v2::ZxdgImportedV2, zxdg_importer_v2::ZxdgImporterV2,
    };
    pub use wayland_protocols::xdg::shell::server::{
        xdg_popup::XdgPopup, xdg_positioner::XdgPositioner, xdg_surface::XdgSurface,
        xdg_toplevel::XdgToplevel, xdg_wm_base::XdgWmBase,
    };
    pub use wayland_protocols::xdg::xdg_output::zv1::server::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1, zxdg_output_v1::ZxdgOutputV1,
    };
    pub use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
        zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    };
    pub use wayland_protocols_wlr::layer_shell::v1::server::{
        zwlr_layer_shell_v1::ZwlrLayerShellV1, zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    };
    pub use wayland_protocols_wlr::screencopy::v1::server::{
        zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
    };
    pub use wayland_protocols_wlr::virtual_pointer::v1::server::{
        zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
        zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    };
    pub use wayland_server::backend::ClientId as BackendClientId;
    pub use wayland_server::protocol::{
        wl_keyboard::WlKeyboard, wl_output::WlOutput, wl_pointer::WlPointer, wl_seat::WlSeat,
        wl_touch::WlTouch,
    };
    pub use wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
    };
}
