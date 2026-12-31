//! The adaptor of `color-management-v1`.

use wayland_protocols::wp::color_management::v1::server::{
    wp_color_management_output_v1::{self, WpColorManagementOutputV1},
    wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
    wp_color_management_surface_v1::{self, WpColorManagementSurfaceV1},
    wp_color_manager_v1::{self, WpColorManagerV1},
    wp_image_description_creator_icc_v1::{self, WpImageDescriptionCreatorIccV1},
    wp_image_description_creator_params_v1::{self, WpImageDescriptionCreatorParamsV1},
    wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
    wp_image_description_reference_v1::{self, WpImageDescriptionReferenceV1},
    wp_image_description_v1::{self, WpImageDescriptionV1},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::colour::{
    ColourDispatch, CreatorRequest, DescriptionEvent, DescriptionRequest, FeedbackRequest,
    InformationEvent, ManagerEvent, ManagerRequest, ObjectKind, OutputRequest, SurfaceRequest,
    VERSION,
};
use crate::{NewObject, ObjectId};

/// The version since which an identity is told whole.
const WHOLE_IDENTITY_SINCE: u32 = 2;

impl Display {
    /// Sends `event` to `object`, a `wp_color_manager_v1`; ignored if the object is already gone. So is
    /// a number that the protocol does not name.
    pub fn send_colour_manager_event(&self, object: &ObjectId, event: ManagerEvent) {
        let Some(manager) = self.resource::<WpColorManagerV1>(object) else {
            return;
        };
        match event {
            ManagerEvent::SupportedIntent(intent) => {
                if let Ok(intent) = intent.try_into() {
                    manager.supported_intent(intent);
                }
            }
            ManagerEvent::SupportedFeature(feature) => {
                if let Ok(feature) = (feature as u32).try_into() {
                    manager.supported_feature(feature);
                }
            }
            ManagerEvent::SupportedTransferFunction(tf) => {
                if let Ok(tf) = tf.try_into() {
                    manager.supported_tf_named(tf);
                }
            }
            ManagerEvent::SupportedPrimaries(primaries) => {
                if let Ok(primaries) = primaries.try_into() {
                    manager.supported_primaries_named(primaries);
                }
            }
            ManagerEvent::Done => manager.done(),
        }
    }

    /// Tells `object`, a `wp_color_management_output_v1`, that its output's description changed; ignored
    /// if the object is already gone.
    pub fn send_colour_output_changed(&self, object: &ObjectId) {
        if let Some(output) = self.resource::<WpColorManagementOutputV1>(object) {
            output.image_description_changed();
        }
    }

    /// Tells `object`, a `wp_color_management_surface_feedback_v1`, that its surface had best use the
    /// description of `identity` now; ignored if the object is already gone.
    pub fn send_preferred_colours_changed(&self, object: &ObjectId, identity: u64) {
        let Some(feedback) = self.resource::<WpColorManagementSurfaceFeedbackV1>(object) else {
            return;
        };
        if feedback.version() >= WHOLE_IDENTITY_SINCE {
            feedback.preferred_changed2((identity >> 32) as u32, identity as u32);
        } else {
            feedback.preferred_changed(low_identity(identity));
        }
    }

    /// Sends `event` to `object`, a `wp_image_description_v1`; ignored if the object is already gone.
    pub fn send_description_event(&self, object: &ObjectId, event: DescriptionEvent) {
        let Some(description) = self.resource::<WpImageDescriptionV1>(object) else {
            return;
        };
        match event {
            DescriptionEvent::Ready { identity }
                if description.version() >= WHOLE_IDENTITY_SINCE =>
            {
                description.ready2((identity >> 32) as u32, identity as u32);
            }
            DescriptionEvent::Ready { identity } => description.ready(low_identity(identity)),
            DescriptionEvent::Failed { cause, message } => {
                if let Ok(cause) = (cause as u32).try_into() {
                    description.failed(cause, message.to_owned());
                }
            }
        }
    }

    /// Sends `events` to `object`, a `wp_image_description_info_v1`; ignored if the object is already
    /// gone.
    pub fn send_description_information(&self, object: &ObjectId, events: &[InformationEvent]) {
        let Some(info) = self.resource::<WpImageDescriptionInfoV1>(object) else {
            return;
        };
        for event in events {
            match *event {
                InformationEvent::Primaries([r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y]) => {
                    info.primaries(r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y);
                }
                InformationEvent::NamedPrimaries(primaries) => {
                    if let Ok(primaries) = primaries.try_into() {
                        info.primaries_named(primaries);
                    }
                }
                InformationEvent::TransferFunction(tf) => {
                    if let Ok(tf) = tf.try_into() {
                        info.tf_named(tf);
                    }
                }
                InformationEvent::Luminances {
                    min,
                    max,
                    reference,
                } => info.luminances(min, max, reference),
                InformationEvent::TargetPrimaries([r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y]) => {
                    info.target_primaries(r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y);
                }
                InformationEvent::TargetLuminance { min, max } => info.target_luminance(min, max),
                InformationEvent::TargetMaxCll(max_cll) => info.target_max_cll(max_cll),
                InformationEvent::TargetMaxFall(max_fall) => info.target_max_fall(max_fall),
                InformationEvent::Done => info.done(),
            }
        }
    }
}

/// An identity for a client of version 1, which may meet one again; never 0, which is invalid.
fn low_identity(identity: u64) -> u32 {
    (identity as u32).max(1)
}

/// Creates the `wp_color_manager_v1` global on `display`, shown to every client.
pub fn create_colour_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WpColorManagerV1, Global> + 'static,
{
    display.create_global::<D, WpColorManagerV1, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<WpColorManagerV1, Global, D> for Adaptor
where
    D: ColourDispatch + Dispatch<WpColorManagerV1, ()> + 'static,
{
    fn bind(
        state: &mut D,
        _display: &DisplayHandle,
        client: &Client,
        resource: New<WpColorManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        let manager = data_init.init(resource, ());
        state.colour_manager_bound(&handle_of(client, &manager));
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpColorManagerV1, (), D> for Adaptor
where
    D: ColourDispatch
        + Dispatch<WpColorManagementOutputV1, ()>
        + Dispatch<WpColorManagementSurfaceV1, ()>
        + Dispatch<WpColorManagementSurfaceFeedbackV1, ()>
        + Dispatch<WpImageDescriptionCreatorIccV1, ()>
        + Dispatch<WpImageDescriptionCreatorParamsV1, ()>
        + Dispatch<WpImageDescriptionV1, ()>
        + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpColorManagerV1,
        request: wp_color_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_color_manager_v1::Request;
        let request = match request {
            Request::Destroy => ManagerRequest::Destroy,
            Request::GetOutput { id, output } => ManagerRequest::GetOutput {
                id: made(client, data_init, id),
                output: ObjectId::from_raw(output.id()),
            },
            Request::GetSurface { id, surface } => ManagerRequest::GetSurface {
                id: made(client, data_init, id),
                surface: ObjectId::from_raw(surface.id()),
            },
            Request::GetSurfaceFeedback { id, surface } => ManagerRequest::GetSurfaceFeedback {
                id: made(client, data_init, id),
                surface: ObjectId::from_raw(surface.id()),
            },
            Request::CreateIccCreator { obj } => {
                data_init.init(obj, ());
                ManagerRequest::CreateIccCreator
            }
            Request::CreateParametricCreator { obj } => ManagerRequest::CreateParametricCreator {
                id: made(client, data_init, obj),
            },
            Request::CreateWindowsScrgb { image_description } => {
                data_init.init(image_description, ());
                ManagerRequest::CreateWindowsScrgb
            }
            Request::CreateWindowsBt2100 { image_description } => {
                data_init.init(image_description, ());
                ManagerRequest::CreateWindowsBt2100
            }
            Request::GetImageDescription {
                image_description,
                reference: _,
            } => ManagerRequest::GetImageDescription {
                id: made(client, data_init, image_description),
            },
            _ => return,
        };
        state.colour_manager_request(&handle_of(client, resource), request);
    }
}

/// Makes the object `new` of a client's request.
fn made<R, I, D>(client: &Client, data_init: &mut DataInit<'_, D>, new: New<R>) -> NewObject<I>
where
    R: Resource + 'static,
    D: Dispatch<R, ()> + 'static,
{
    NewObject::new(handle_of(client, &data_init.init(new, ())))
}

impl<D> Dispatch<WpColorManagementOutputV1, (), D> for Adaptor
where
    D: ColourDispatch + Dispatch<WpImageDescriptionV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpColorManagementOutputV1,
        request: wp_color_management_output_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_color_management_output_v1::Request;
        let request = match request {
            Request::Destroy => OutputRequest::Destroy,
            Request::GetImageDescription { image_description } => {
                OutputRequest::GetImageDescription {
                    id: made(client, data_init, image_description),
                }
            }
            _ => return,
        };
        state.colour_output_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &WpColorManagementOutputV1,
        _data: &(),
    ) {
        state.colour_object_destroyed(ObjectKind::Output, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WpColorManagementSurfaceV1, (), D> for Adaptor
where
    D: ColourDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpColorManagementSurfaceV1,
        request: wp_color_management_surface_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        use wp_color_management_surface_v1::Request;
        let request = match request {
            Request::Destroy => SurfaceRequest::Destroy,
            Request::SetImageDescription {
                image_description,
                render_intent,
            } => SurfaceRequest::SetImageDescription {
                description: ObjectId::from_raw(image_description.id()),
                render_intent: render_intent.into(),
            },
            Request::UnsetImageDescription => SurfaceRequest::UnsetImageDescription,
            _ => return,
        };
        state.colour_surface_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &WpColorManagementSurfaceV1,
        _data: &(),
    ) {
        state.colour_object_destroyed(ObjectKind::Surface, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WpColorManagementSurfaceFeedbackV1, (), D> for Adaptor
where
    D: ColourDispatch + Dispatch<WpImageDescriptionV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpColorManagementSurfaceFeedbackV1,
        request: wp_color_management_surface_feedback_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_color_management_surface_feedback_v1::Request;
        let request = match request {
            Request::Destroy => FeedbackRequest::Destroy,
            Request::GetPreferred { image_description }
            | Request::GetPreferredParametric { image_description } => {
                FeedbackRequest::GetPreferred {
                    id: made(client, data_init, image_description),
                }
            }
            _ => return,
        };
        state.colour_feedback_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &WpColorManagementSurfaceFeedbackV1,
        _data: &(),
    ) {
        state.colour_object_destroyed(ObjectKind::Feedback, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WpImageDescriptionCreatorParamsV1, (), D> for Adaptor
where
    D: ColourDispatch + Dispatch<WpImageDescriptionV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpImageDescriptionCreatorParamsV1,
        request: wp_image_description_creator_params_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_image_description_creator_params_v1::Request;
        let request = match request {
            Request::Create { image_description } => CreatorRequest::Create {
                id: made(client, data_init, image_description),
            },
            Request::SetTfNamed { tf } => CreatorRequest::SetTransferFunction(tf.into()),
            Request::SetTfPower { eexp: _ } => CreatorRequest::SetPowerCurve,
            Request::SetPrimariesNamed { primaries } => {
                CreatorRequest::SetNamedPrimaries(primaries.into())
            }
            Request::SetPrimaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => CreatorRequest::SetPrimaries([r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y]),
            Request::SetLuminances {
                min_lum,
                max_lum,
                reference_lum,
            } => CreatorRequest::SetLuminances {
                min: min_lum,
                max: max_lum,
                reference: reference_lum,
            },
            Request::SetMasteringDisplayPrimaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => CreatorRequest::SetMasteringPrimaries([r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y]),
            Request::SetMasteringLuminance { min_lum, max_lum } => {
                CreatorRequest::SetMasteringLuminance {
                    min: min_lum,
                    max: max_lum,
                }
            }
            Request::SetMaxCll { max_cll } => CreatorRequest::SetMaxCll(max_cll),
            Request::SetMaxFall { max_fall } => CreatorRequest::SetMaxFall(max_fall),
            _ => return,
        };
        state.description_creator_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &WpImageDescriptionCreatorParamsV1,
        _data: &(),
    ) {
        state.colour_object_destroyed(ObjectKind::Creator, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WpImageDescriptionV1, (), D> for Adaptor
where
    D: ColourDispatch + Dispatch<WpImageDescriptionInfoV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpImageDescriptionV1,
        request: wp_image_description_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_image_description_v1::Request;
        let request = match request {
            Request::Destroy => DescriptionRequest::Destroy,
            Request::GetInformation { information } => DescriptionRequest::GetInformation {
                id: made(client, data_init, information),
            },
            _ => return,
        };
        state.description_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &WpImageDescriptionV1,
        _data: &(),
    ) {
        state.colour_object_destroyed(ObjectKind::Description, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WpImageDescriptionInfoV1, (), D> for Adaptor
where
    D: ColourDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WpImageDescriptionInfoV1,
        _request: wp_image_description_info_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // It has none.
    }
}

impl<D> Dispatch<WpImageDescriptionCreatorIccV1, (), D> for Adaptor
where
    D: ColourDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WpImageDescriptionCreatorIccV1,
        _request: wp_image_description_creator_icc_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Never read: the request that makes it ends its client, Yuna listing no ICC.
    }
}

impl<D> Dispatch<WpImageDescriptionReferenceV1, (), D> for Adaptor
where
    D: ColourDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WpImageDescriptionReferenceV1,
        _request: wp_image_description_reference_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Never made: no protocol that Yuna offers gives references.
    }
}

/// Wires colour management's interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`ColourDispatch`].
#[macro_export]
macro_rules! delegate_colour {
    ($state:ty) => {
        $crate::__delegate!($state, global WpColorManagerV1, $crate::Global);
        $crate::__delegate!($state, object WpColorManagerV1);
        $crate::__delegate!($state, object WpColorManagementOutputV1);
        $crate::__delegate!($state, object WpColorManagementSurfaceV1);
        $crate::__delegate!($state, object WpColorManagementSurfaceFeedbackV1);
        $crate::__delegate!($state, object WpImageDescriptionCreatorIccV1);
        $crate::__delegate!($state, object WpImageDescriptionCreatorParamsV1);
        $crate::__delegate!($state, object WpImageDescriptionInfoV1);
        $crate::__delegate!($state, object WpImageDescriptionReferenceV1);
        $crate::__delegate!($state, object WpImageDescriptionV1);
    };
}
