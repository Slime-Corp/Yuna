//! `color-management-v1` (version 3): requests, events, errors and the small dispatch trait
//! implemented by the core.
//!
//! Every value keeps the protocol's units and numbers: `yuna-colour` holds what they mean.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `wp_color_manager_v1` Yuna offers: wayland-protocols 0.32.13's.
pub const VERSION: u32 = 3;

/// Marker type for a newly created `wp_color_management_output_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputInterface;

/// Marker type for a newly created `wp_color_management_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceInterface;

/// Marker type for a newly created `wp_color_management_surface_feedback_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedbackInterface;

/// Marker type for a newly created `wp_image_description_creator_params_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreatorInterface;

/// Marker type for a newly created `wp_image_description_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DescriptionInterface;

/// Marker type for a newly created `wp_image_description_info_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InformationInterface;

/// Declares the errors of an interface, each with its number on the wire.
macro_rules! errors {
    ($(#[$about:meta])* $name:ident { $($(#[$why:meta])* $error:ident = $code:literal,)* }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u32)]
        pub enum $name {
            $($(#[$why])* $error = $code,)*
        }

        impl $name {
            /// Builds a [`ProtocolError`] posted on `object`.
            pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
                ProtocolError::new(object, self as u32, message)
            }
        }
    };
}

errors! {
    /// Protocol errors on `wp_color_manager_v1`.
    ManagerError {
        /// A request of a feature that is not listed.
        UnsupportedFeature = 0,
        /// The surface has a colour management surface already.
        SurfaceExists = 1,
    }
}

errors! {
    /// Protocol errors on `wp_color_management_surface_v1`.
    SurfaceError {
        /// A render intent that is not listed.
        RenderIntent = 0,
        /// An image description that is not ready.
        ImageDescription = 1,
        /// The surface was destroyed.
        Inert = 2,
    }
}

errors! {
    /// Protocol errors on `wp_color_management_surface_feedback_v1`.
    FeedbackError {
        /// The surface was destroyed.
        Inert = 0,
    }
}

errors! {
    /// Protocol errors on `wp_image_description_creator_params_v1`.
    CreatorError {
        /// The transfer function or the primaries are missing.
        IncompleteSet = 0,
        /// A property set twice.
        AlreadySet = 1,
        /// A request of a feature that is not listed.
        UnsupportedFeature = 2,
        /// A transfer function that is not listed.
        InvalidTf = 3,
        /// Primaries that are not listed.
        InvalidPrimariesNamed = 4,
        /// A luminance that contradicts another.
        InvalidLuminance = 5,
    }
}

errors! {
    /// Protocol errors on `wp_image_description_v1`.
    DescriptionError {
        /// The description is not ready: it failed.
        NotReady = 0,
        /// The description is one that a client made, which gives no information.
        NoInformation = 1,
    }
}

/// How colours are fitted to an output: the one that every compositor offers.
pub const PERCEPTUAL_INTENT: u32 = 0;

/// What a compositor may offer beyond the least that the protocol asks, those of Yuna's list alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Feature {
    /// Descriptions made from parameters.
    Parametric = 1,
    /// Primaries given by their chromaticities.
    SetPrimaries = 2,
    /// Luminances of the primaries' volume.
    SetLuminances = 4,
    /// The target volume of the mastering display.
    SetMasteringDisplayPrimaries = 5,
}

/// Events on `wp_color_manager_v1`, told to each client that binds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerEvent {
    /// A render intent offered, by its number in the protocol.
    SupportedIntent(u32),
    /// A feature offered.
    SupportedFeature(Feature),
    /// A transfer function offered, by its number in the protocol.
    SupportedTransferFunction(u32),
    /// Named primaries offered, by their number in the protocol.
    SupportedPrimaries(u32),
    /// All was told.
    Done,
}

/// Requests on `wp_color_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global; the objects it made live on.
    Destroy,
    /// Make the object that tells an output's colours.
    GetOutput {
        /// The newly created `wp_color_management_output_v1`.
        id: NewObject<OutputInterface>,
        /// The `wl_output`.
        output: ObjectId,
    },
    /// Make the object that sets a surface's colours.
    GetSurface {
        /// The newly created `wp_color_management_surface_v1`.
        id: NewObject<SurfaceInterface>,
        /// The `wl_surface`.
        surface: ObjectId,
    },
    /// Make the object that tells the colours a surface had best use.
    GetSurfaceFeedback {
        /// The newly created `wp_color_management_surface_feedback_v1`.
        id: NewObject<FeedbackInterface>,
        /// The `wl_surface`.
        surface: ObjectId,
    },
    /// Make the object that takes an ICC profile.
    CreateIccCreator,
    /// Make the object that takes a description's parameters.
    CreateParametricCreator {
        /// The newly created `wp_image_description_creator_params_v1`.
        id: NewObject<CreatorInterface>,
    },
    /// Make Windows' scRGB description.
    CreateWindowsScrgb,
    /// Make Windows' BT.2100 description.
    CreateWindowsBt2100,
    /// Make a description from a reference that another protocol gave.
    GetImageDescription {
        /// The newly created `wp_image_description_v1`.
        id: NewObject<DescriptionInterface>,
    },
}

/// Requests on `wp_color_management_output_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputRequest {
    /// The client destroys the object.
    Destroy,
    /// The output's description.
    GetImageDescription {
        /// The newly created `wp_image_description_v1`.
        id: NewObject<DescriptionInterface>,
    },
}

/// Requests on `wp_color_management_surface_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceRequest {
    /// The client destroys the object: its surface has no description from its next commit on.
    Destroy,
    /// What the surface's colours mean, from its next commit on.
    SetImageDescription {
        /// The `wp_image_description_v1`.
        description: ObjectId,
        /// The render intent, by its number in the protocol, as the client gives it: any number.
        render_intent: u32,
    },
    /// The surface has no description from its next commit on.
    UnsetImageDescription,
}

/// Requests on `wp_color_management_surface_feedback_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedbackRequest {
    /// The client destroys the object.
    Destroy,
    /// The description that the surface had best use, of any kind or made from parameters: Yuna's
    /// are all of the latter.
    GetPreferred {
        /// The newly created `wp_image_description_v1`.
        id: NewObject<DescriptionInterface>,
    },
}

/// Requests on `wp_image_description_creator_params_v1`. Each number is as the client gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreatorRequest {
    /// Make the description, which ends the object.
    Create {
        /// The newly created `wp_image_description_v1`.
        id: NewObject<DescriptionInterface>,
    },
    /// A transfer function, by its number in the protocol.
    SetTransferFunction(u32),
    /// A transfer function that is a power curve.
    SetPowerCurve,
    /// Primaries, by their number in the protocol.
    SetNamedPrimaries(u32),
    /// Primaries and white, by their chromaticities: red, green, blue, white, x before y.
    SetPrimaries([i32; 8]),
    /// The luminances of the primaries' volume.
    SetLuminances {
        /// The minimum, in ten-thousandths of a cd/m².
        min: u32,
        /// The maximum, in cd/m².
        max: u32,
        /// The reference white, in cd/m².
        reference: u32,
    },
    /// The mastering display's primaries and white, in the order of `SetPrimaries`.
    SetMasteringPrimaries([i32; 8]),
    /// The mastering display's luminances.
    SetMasteringLuminance {
        /// The minimum, in ten-thousandths of a cd/m².
        min: u32,
        /// The maximum, in cd/m².
        max: u32,
    },
    /// The maximum content light level, in cd/m².
    SetMaxCll(u32),
    /// The maximum frame-average light level, in cd/m².
    SetMaxFall(u32),
}

/// Requests on `wp_image_description_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DescriptionRequest {
    /// The client destroys the object; the surfaces that use it keep what it describes.
    Destroy,
    /// What the description holds.
    GetInformation {
        /// The newly created `wp_image_description_info_v1`.
        id: NewObject<InformationInterface>,
    },
}

/// Why a description failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Cause {
    /// It is none that Yuna can use.
    Unsupported = 1,
    /// Its output is gone.
    NoOutput = 3,
}

/// Events on `wp_image_description_v1`, one for each object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptionEvent {
    /// It can be used.
    Ready {
        /// What tells it from every other: never 0. A client below version 2 is told its lower half.
        identity: u64,
    },
    /// It never will be.
    Failed {
        /// Why, for the program.
        cause: Cause,
        /// Why, for whoever reads its log.
        message: &'static str,
    },
}

/// Events on `wp_image_description_info_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InformationEvent {
    /// Primaries and white: red, green, blue, white, x before y.
    Primaries([i32; 8]),
    /// The same, by their number in the protocol.
    NamedPrimaries(u32),
    /// The transfer function, by its number in the protocol.
    TransferFunction(u32),
    /// The luminances of the primaries' volume, in the units of [`CreatorRequest::SetLuminances`].
    Luminances {
        /// The minimum.
        min: u32,
        /// The maximum.
        max: u32,
        /// The reference white.
        reference: u32,
    },
    /// The target volume's primaries and white, in the order of `Primaries`.
    TargetPrimaries([i32; 8]),
    /// The target volume's luminances.
    TargetLuminance {
        /// The minimum.
        min: u32,
        /// The maximum.
        max: u32,
    },
    /// The maximum content light level.
    TargetMaxCll(u32),
    /// The maximum frame-average light level.
    TargetMaxFall(u32),
    /// All was told, which ends the object.
    Done,
}

/// The kinds of objects whose end the core is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// A `wp_color_management_output_v1`.
    Output,
    /// A `wp_color_management_surface_v1`.
    Surface,
    /// A `wp_color_management_surface_feedback_v1`.
    Feedback,
    /// A `wp_image_description_creator_params_v1`.
    Creator,
    /// A `wp_image_description_v1`.
    Description,
}

/// Small dispatch trait for `color-management-v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them. The
/// events of a `wp_image_description_info_v1` alone wait for the end of the dispatch: the last ends the
/// object, which wayland-server cannot do within the request that makes it.
pub trait ColourDispatch {
    /// Called when a client binds the global, for what is offered to be told.
    fn colour_manager_bound(&mut self, object: &ObjectHandle);

    /// Handles a request on a `wp_color_manager_v1`.
    fn colour_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on a `wp_color_management_output_v1`.
    fn colour_output_request(&mut self, object: &ObjectHandle, request: OutputRequest);

    /// Handles a request on a `wp_color_management_surface_v1`.
    fn colour_surface_request(&mut self, object: &ObjectHandle, request: SurfaceRequest);

    /// Handles a request on a `wp_color_management_surface_feedback_v1`.
    fn colour_feedback_request(&mut self, object: &ObjectHandle, request: FeedbackRequest);

    /// Handles a request on a `wp_image_description_creator_params_v1`.
    fn description_creator_request(&mut self, object: &ObjectHandle, request: CreatorRequest);

    /// Handles a request on a `wp_image_description_v1`.
    fn description_request(&mut self, object: &ObjectHandle, request: DescriptionRequest);

    /// Called when an object is destroyed, by request or as its client left.
    fn colour_object_destroyed(&mut self, kind: ObjectKind, object: &ObjectId);
}
