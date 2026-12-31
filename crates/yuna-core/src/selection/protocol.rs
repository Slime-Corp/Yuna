//! The three selection protocols' objects on wayland-server: their managers, a client's sources
//! ([`Offers`], bounded), its devices ([`Device`], bounded per client), and the offers it is
//! given. `wl_data_device`'s drags start here and go on in `drag.rs` and `input.rs`.
//!
//! What a request may do is decided here; who owns a selection, and who is told, in `mod.rs`. A
//! request past a bound, or from a client that may not make it, is left alone, never a protocol
//! error ([ADR-0131](../../../../docs/adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)):
//! the errors are those the protocols name.

use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Mutex, MutexGuard};

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1::{self, ZwpPrimarySelectionDeviceManagerV1},
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};
use wayland_server::backend::ClientId;
use wayland_server::protocol::wl_data_device::{self, WlDataDevice};
use wayland_server::protocol::wl_data_device_manager::{self, DndAction, WlDataDeviceManager};
use wayland_server::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_server::protocol::wl_data_source::{self, WlDataSource};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::{DragSource, MAX_DEVICES_PER_CLIENT, Reader, SelectionOwner};
use crate::locks::lock;
use crate::state::{State, client_number, is_trusted, number_of};
use yuna_types::Selection;

/// How many MIME types a source offers, and how many bytes their names hold together. A program
/// offers a few, an office suite some thirty of 20 to 250 bytes. Every one is sent to each
/// device told of the selection: one past either bound is left out. A client with as many devices
/// as it may have ([`MAX_DEVICES_PER_CLIENT`]), told both selections twice, as often as a round
/// tells what others copy, is so sent 640 KiB at most, within the 1 MiB its buffer holds. Its own
/// copies, told at once each, may pass it: that ends it alone.
pub(super) const MAX_MIME_TYPES_PER_SOURCE: usize = 256;
pub(super) const MAX_MIME_TYPES_BYTES_PER_SOURCE: usize = 16 * 1024;

/// The three managers' and their globals' data.
pub(crate) struct Manager;

/// Creates the managers' globals.
pub(super) fn manager_globals(display: &DisplayHandle) {
    display.create_global::<State, WlDataDeviceManager, _>(3, Manager);
    display.create_global::<State, ZwpPrimarySelectionDeviceManagerV1, _>(1, Manager);
    display.create_global::<State, ExtDataControlManagerV1, _>(1, Manager);
}

/// What a source of any of the three protocols offers: its object's data.
#[derive(Debug, Default)]
pub(crate) struct Offers {
    offered: Mutex<Offered>,
}

#[derive(Debug)]
struct Offered {
    mime_types: Vec<String>,
    /// The bytes of `mime_types` together.
    bytes: usize,
    /// The actions a drag of it offers, `wl_data_source`'s alone.
    actions: DndAction,
    /// The selection it was last set as.
    set_as: Option<Selection>,
    /// What its drag's target answered last, once it did, and what the source was told of it.
    accepted_type: Answer<Option<String>>,
    action: Answer<DndAction>,
}

/// An answer that changes, and the last that was told: those between are told to no one.
#[derive(Debug)]
struct Answer<T> {
    last: Option<T>,
    told: Option<T>,
}

impl<T> Default for Answer<T> {
    fn default() -> Answer<T> {
        Answer {
            last: None,
            told: None,
        }
    }
}

impl<T: Clone + PartialEq> Answer<T> {
    /// The last answer, if it is yet to be told: it is told now.
    fn take_news(&mut self) -> Option<T> {
        if self.last == self.told {
            return None;
        }
        self.told.clone_from(&self.last);
        self.told.clone()
    }
}

impl Default for Offered {
    fn default() -> Offered {
        Offered {
            mime_types: Vec::new(),
            bytes: 0,
            actions: DndAction::empty(),
            set_as: None,
            accepted_type: Answer::default(),
            action: Answer::default(),
        }
    }
}

impl Offers {
    fn lock(&self) -> MutexGuard<'_, Offered> {
        lock(&self.offered)
    }

    /// Adds `mime_type`, unless it passes [`MAX_MIME_TYPES_PER_SOURCE`] or
    /// [`MAX_MIME_TYPES_BYTES_PER_SOURCE`].
    fn add(&self, mime_type: String) {
        let mut offered = self.lock();
        let bytes = offered.bytes + mime_type.len();
        if offered.mime_types.len() >= MAX_MIME_TYPES_PER_SOURCE
            || bytes > MAX_MIME_TYPES_BYTES_PER_SOURCE
        {
            tracing::debug!("a source's MIME type is left out: it offers too many");
            return;
        }
        offered.bytes = bytes;
        offered.mime_types.push(mime_type);
    }

    pub(super) fn each_mime_type(&self, each: impl FnMut(&str)) {
        self.lock()
            .mime_types
            .iter()
            .map(String::as_str)
            .for_each(each);
    }

    pub(super) fn offers(&self, mime_type: &str) -> bool {
        self.lock().mime_types.iter().any(|m| m == mime_type)
    }

    pub(super) fn actions(&self) -> DndAction {
        self.lock().actions
    }

    /// Its drag's target accepts `mime_type`, or nothing.
    pub(super) fn is_accepted_as(&self, mime_type: Option<String>) {
        self.lock().accepted_type.last = Some(mime_type);
    }

    /// Its drag will take `action`.
    pub(super) fn will_take(&self, action: DndAction) {
        self.lock().action.last = Some(action);
    }

    /// What its client is yet to be told of its drag's target, and is told now: the type accepted and
    /// the action.
    pub(super) fn take_answers(&self) -> (Option<Option<String>>, Option<DndAction>) {
        let mut offered = self.lock();
        (
            offered.accepted_type.take_news(),
            offered.action.take_news(),
        )
    }
}

/// What `source`, a client's `wl_data_source`, offers: every one's data is [`Offers`].
pub(super) fn offers_of(source: &WlDataSource) -> Option<&Offers> {
    source.data::<Offers>()
}

/// A client's source, of one of the three protocols.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ClientSource {
    Data(WlDataSource),
    Primary(ZwpPrimarySelectionSourceV1),
    Control(ExtDataControlSourceV1),
}

impl ClientSource {
    /// The client it is of: none once that client left.
    pub(super) fn client(&self) -> Option<yuna_types::ClientId> {
        let number = match self {
            ClientSource::Data(source) => client_number(source),
            ClientSource::Primary(source) => client_number(source),
            ClientSource::Control(source) => client_number(source),
        };
        number.map(yuna_types::ClientId)
    }

    /// What it offers; its data is always there, even once it is destroyed.
    fn data(&self) -> Option<&Offers> {
        match self {
            ClientSource::Data(source) => offers_of(source),
            ClientSource::Primary(source) => source.data::<Offers>(),
            ClientSource::Control(source) => source.data::<Offers>(),
        }
    }

    pub(super) fn each_mime_type(&self, each: impl FnMut(&str)) {
        if let Some(offers) = self.data() {
            offers.each_mime_type(each);
        }
    }

    pub(super) fn offers(&self, mime_type: &str) -> bool {
        self.data().is_some_and(|offers| offers.offers(mime_type))
    }

    /// Asks its client to write it as `mime_type` into `pipe`; a source destroyed is asked
    /// nothing, and the reader sees its pipe end.
    pub(super) fn send(&self, mime_type: String, pipe: &OwnedFd) {
        match self {
            ClientSource::Data(source) => source.send(mime_type, pipe.as_fd()),
            ClientSource::Primary(source) => source.send(mime_type, pipe.as_fd()),
            ClientSource::Control(source) => source.send(mime_type, pipe.as_fd()),
        }
    }

    pub(super) fn cancelled(&self) {
        match self {
            ClientSource::Data(source) => source.cancelled(),
            ClientSource::Primary(source) => source.cancelled(),
            ClientSource::Control(source) => source.cancelled(),
        }
    }

    /// Notes that it is set as the seat's `selection`; false when it was set as one before.
    fn mark_set(&self, selection: Selection) -> bool {
        self.data()
            .is_some_and(|offers| offers.lock().set_as.replace(selection).is_none())
    }
}

/// A client's device, told of its seat's selections.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Device {
    /// `wl_data_device`: the clipboard, and drags.
    Data(WlDataDevice),
    /// The primary selection's.
    Primary(ZwpPrimarySelectionDeviceV1),
    /// `ext-data-control-v1`'s: both selections, whatever has the focus.
    Control(ExtDataControlDeviceV1),
}

impl Device {
    /// Whether it is told of the selections only while its client has the keyboard focus.
    pub(super) fn follows_focus(&self) -> bool {
        !matches!(self, Device::Control(_))
    }

    /// Tells it that `selection` is `owner`'s, with a new offer, or empty; nothing if its
    /// protocol does not carry that selection.
    pub(super) fn tell(
        &self,
        display: &DisplayHandle,
        selection: Selection,
        owner: Option<&SelectionOwner>,
    ) {
        match (self, selection) {
            (Device::Data(device), Selection::Clipboard) => {
                let offer = owner.and_then(|owner| {
                    let offer: WlDataOffer = new_offer(display, device, owner)?;
                    device.data_offer(&offer);
                    owner.each_mime_type(|mime_type| offer.offer(mime_type.to_owned()));
                    Some(offer)
                });
                device.selection(offer.as_ref());
            }
            (Device::Primary(device), Selection::Primary) => {
                let offer = owner.and_then(|owner| {
                    let offer: ZwpPrimarySelectionOfferV1 = new_offer(display, device, owner)?;
                    device.data_offer(&offer);
                    owner.each_mime_type(|mime_type| offer.offer(mime_type.to_owned()));
                    Some(offer)
                });
                device.selection(offer.as_ref());
            }
            (Device::Control(device), _) => {
                let offer = owner.and_then(|owner| {
                    let offer: ExtDataControlOfferV1 = new_offer(display, device, owner)?;
                    device.data_offer(&offer);
                    owner.each_mime_type(|mime_type| offer.offer(mime_type.to_owned()));
                    Some(offer)
                });
                match selection {
                    Selection::Clipboard => device.selection(offer.as_ref()),
                    Selection::Primary => device.primary_selection(offer.as_ref()),
                }
            }
            (Device::Data(_), Selection::Primary) | (Device::Primary(_), Selection::Clipboard) => {}
        }
    }
}

/// An offer's data: whose selection it reads.
pub(crate) struct SelectionOffer {
    owner: SelectionOwner,
}

/// A new offer of `owner`'s selection for the client of `device`; none if that client is gone.
fn new_offer<Offer, D>(display: &DisplayHandle, device: &D, owner: &SelectionOwner) -> Option<Offer>
where
    Offer: Resource + 'static,
    D: Resource,
    State: Dispatch<Offer, SelectionOffer>,
{
    let client = device.client()?;
    let data = SelectionOffer {
        owner: owner.clone(),
    };
    client
        .create_resource::<Offer, SelectionOffer, State>(display, device.version(), data)
        .ok()
}

/// A device's data: whether it is inert, its client having [`MAX_DEVICES_PER_CLIENT`] already, or
/// the seat being closed.
#[derive(Clone, Copy)]
pub(crate) struct IsInert(bool);

/// Whether a new device of `client` is inert.
fn is_new_device_inert(state: &mut State, client: &Client) -> IsInert {
    let devices = state
        .seat_selections()
        .map(|selections| selections.devices_of(&client.id()).len());
    match devices {
        Some(devices) if devices < MAX_DEVICES_PER_CLIENT => IsInert(false),
        Some(_) => {
            tracing::debug!("a selection device is inert: its client has too many");
            IsInert(true)
        }
        None => IsInert(true),
    }
}

/// Keeps `device`, just made by `client`, and tells it the selections there now, if
/// they are its client's to know: the client with the focus, or a data-control client.
fn add_device(state: &mut State, client: &Client, inert: IsInert, device: Device) {
    let selections = state.seat_selections().filter(|_| !inert.0);
    let Some(selections) = selections else {
        // A data-control object that is no longer valid says so.
        if let Device::Control(device) = device {
            device.finished();
        }
        return;
    };
    let id = client.id();
    selections
        .devices
        .entry(id.clone())
        .or_default()
        .push(device.clone());
    if device.follows_focus() && !selections.has_focus(&id) {
        return;
    }
    let owners = Selection::BOTH.map(|s| (s, selections.selection(s).owner.clone()));
    for (selection, owner) in owners {
        device.tell(&state.display_handle, selection, owner.as_ref());
    }
}

/// Forgets `device` of `client`, destroyed.
fn remove_device(state: &mut State, client: &ClientId, device: &Device) {
    let selections = &mut state.serving.selections.seat;
    if let Some(devices) = selections.devices.get_mut(client) {
        devices.retain(|known| known != device);
        if devices.is_empty() {
            selections.devices.remove(client);
        }
    }
}

/// A source of `client` destroyed, by it or with it: a selection it was empties.
fn source_destroyed(state: &mut State, client: &ClientId, source: &ClientSource) {
    if let Some(selection) = selection_of(state, source) {
        state.set_selection_on_wayland(selection, None, Some(client));
    }
}

/// The selection `source` is now, if it is one.
fn selection_of(state: &State, source: &ClientSource) -> Option<Selection> {
    let selection = source.data()?.lock().set_as?;
    let current = state.selection_owner(selection);
    matches!(current, Some(SelectionOwner::Client(current)) if current == source)
        .then_some(selection)
}

/// Whether `source` is a selection now.
pub(crate) fn is_selection(state: &State, source: &WlDataSource) -> bool {
    selection_of(state, &ClientSource::Data(source.clone())).is_some()
}

/// `client` sets the seat's `selection` to `source`, or to none, in answer to the action of
/// `serial`. Refused when it may not ([`State::action_answered`]), and on an inert device: its
/// source is cancelled, for a program told nothing believes the selection its own and pastes its
/// old data. The selection's own source, set again, stays.
fn set_selection(
    state: &mut State,
    client: &Client,
    inert: IsInert,
    selection: Selection,
    source: Option<ClientSource>,
    serial: u32,
) {
    let answered = state.action_answered(&client.id(), selection, serial);
    let Some(action) = answered.filter(|_| !inert.0) else {
        tracing::debug!("a selection is refused: its client answers no recent action");
        if let Some(source) = source
            && selection_of(state, &source).is_none()
        {
            source.cancelled();
        }
        return;
    };
    // The protocols let a source be set once. Clients set again the one that is the selection,
    // which changes nothing; one replaced since was told so, and would have Yuna send others all
    // its types again for a request of a few bytes.
    if let Some(source) = &source
        && !source.mark_set(selection)
        && selection_of(state, source).is_none()
    {
        tracing::debug!("a selection is refused: its source was replaced before");
        source.cancelled();
        return;
    }
    state.note_answer(selection, Some(action));
    state.set_selection_on_wayland(
        selection,
        source.map(SelectionOwner::Client),
        Some(&client.id()),
    );
}

/// A data-control client, `client`, sets its seat's `selection` to `source`, or to none, whatever
/// has the focus; an inert device's source is cancelled. False, nothing set, when the source was set
/// before: a protocol error.
fn set_controlled_selection(
    state: &mut State,
    client: &Client,
    inert: IsInert,
    selection: Selection,
    source: Option<ClientSource>,
) -> bool {
    if inert.0 {
        if let Some(source) = source {
            source.cancelled();
        }
        return true;
    }
    if let Some(source) = &source
        && !source.mark_set(selection)
    {
        return false;
    }
    state.note_answer(selection, None);
    state.set_selection_on_wayland(
        selection,
        source.map(SelectionOwner::Client),
        Some(&client.id()),
    );
    true
}

/// `client` reads an offer as `mime_type` into `pipe`: from the owner it was made for, though
/// another replaced it since. A type not offered, and a source gone, are left: the reader sees
/// its pipe end.
fn receive(
    state: &mut State,
    client: &Client,
    offer: &SelectionOffer,
    mime_type: String,
    pipe: OwnedFd,
) {
    if offer.owner.offers(&mime_type) {
        // A client always has a number: a read without one would end at once.
        if let Some(number) = number_of(client) {
            let reader = Reader::Client(yuna_types::ClientId(number));
            state.send_selection(&offer.owner, mime_type, pipe, reader);
        }
    } else {
        tracing::debug!("a read of a selection is left: its type was not offered");
    }
}

impl GlobalDispatch<WlDataDeviceManager, Manager> for State {
    fn bind(
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WlDataDeviceManager>,
        _global: &Manager,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }
}

impl Dispatch<WlDataDeviceManager, Manager> for State {
    fn request(
        state: &mut State,
        client: &Client,
        _manager: &WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _data: &Manager,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                data_init.init(id, Offers::default());
            }
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                let inert = is_new_device_inert(state, client);
                let device = data_init.init(id, inert);
                add_device(state, client, inert, Device::Data(device));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, Offers> for State {
    fn request(
        _state: &mut State,
        _client: &Client,
        _source: &WlDataSource,
        request: wl_data_source::Request,
        offers: &Offers,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            wl_data_source::Request::Offer { mime_type } => offers.add(mime_type),
            wl_data_source::Request::SetActions {
                dnd_actions: WEnum::Value(actions),
            } => offers.lock().actions = actions,
            _ => {}
        }
    }

    fn destroyed(state: &mut State, client: ClientId, source: &WlDataSource, _offers: &Offers) {
        source_destroyed(state, &client, &ClientSource::Data(source.clone()));
    }
}

impl Dispatch<WlDataDevice, IsInert> for State {
    fn request(
        state: &mut State,
        client: &Client,
        device: &WlDataDevice,
        request: wl_data_device::Request,
        inert: &IsInert,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            wl_data_device::Request::SetSelection { source, serial } => {
                let source = source.map(ClientSource::Data);
                set_selection(state, client, *inert, Selection::Clipboard, source, serial);
            }
            wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                serial,
            } => {
                if inert.0 {
                    if let Some(source) = source {
                        source.cancelled();
                    }
                    return;
                }
                let source = match source {
                    Some(source) => DragSource::Client(source),
                    None => DragSource::Local(origin.clone()),
                };
                if state
                    .start_drag(source, &origin, icon.as_ref(), serial)
                    .is_err()
                {
                    device.post_error(
                        wl_data_device::Error::Role,
                        "the drag's icon has another role already",
                    );
                }
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut State, client: ClientId, device: &WlDataDevice, _inert: &IsInert) {
        remove_device(state, &client, &Device::Data(device.clone()));
    }
}

impl Dispatch<WlDataOffer, SelectionOffer> for State {
    fn request(
        state: &mut State,
        client: &Client,
        _offer: &WlDataOffer,
        request: wl_data_offer::Request,
        offer: &SelectionOffer,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        // The other requests are a drag's.
        if let wl_data_offer::Request::Receive { mime_type, fd } = request {
            receive(state, client, offer, mime_type, fd);
        }
    }
}

impl GlobalDispatch<ZwpPrimarySelectionDeviceManagerV1, Manager> for State {
    fn bind(
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwpPrimarySelectionDeviceManagerV1>,
        _global: &Manager,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceManagerV1, Manager> for State {
    fn request(
        state: &mut State,
        client: &Client,
        _manager: &ZwpPrimarySelectionDeviceManagerV1,
        request: zwp_primary_selection_device_manager_v1::Request,
        _data: &Manager,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            zwp_primary_selection_device_manager_v1::Request::CreateSource { id } => {
                data_init.init(id, Offers::default());
            }
            zwp_primary_selection_device_manager_v1::Request::GetDevice { id, .. } => {
                let inert = is_new_device_inert(state, client);
                let device = data_init.init(id, inert);
                add_device(state, client, inert, Device::Primary(device));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Offers> for State {
    fn request(
        _state: &mut State,
        _client: &Client,
        _source: &ZwpPrimarySelectionSourceV1,
        request: zwp_primary_selection_source_v1::Request,
        offers: &Offers,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zwp_primary_selection_source_v1::Request::Offer { mime_type } = request {
            offers.add(mime_type);
        }
    }

    fn destroyed(
        state: &mut State,
        client: ClientId,
        source: &ZwpPrimarySelectionSourceV1,
        _offers: &Offers,
    ) {
        source_destroyed(state, &client, &ClientSource::Primary(source.clone()));
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, IsInert> for State {
    fn request(
        state: &mut State,
        client: &Client,
        _device: &ZwpPrimarySelectionDeviceV1,
        request: zwp_primary_selection_device_v1::Request,
        inert: &IsInert,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zwp_primary_selection_device_v1::Request::SetSelection { source, serial } = request {
            let source = source.map(ClientSource::Primary);
            set_selection(state, client, *inert, Selection::Primary, source, serial);
        }
    }

    fn destroyed(
        state: &mut State,
        client: ClientId,
        device: &ZwpPrimarySelectionDeviceV1,
        _inert: &IsInert,
    ) {
        remove_device(state, &client, &Device::Primary(device.clone()));
    }
}

impl Dispatch<ZwpPrimarySelectionOfferV1, SelectionOffer> for State {
    fn request(
        state: &mut State,
        client: &Client,
        _offer: &ZwpPrimarySelectionOfferV1,
        request: zwp_primary_selection_offer_v1::Request,
        offer: &SelectionOffer,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zwp_primary_selection_offer_v1::Request::Receive { mime_type, fd } = request {
            receive(state, client, offer, mime_type, fd);
        }
    }
}

/// `ext-data-control-v1` is seen by every client but the sandboxed ones.
impl GlobalDispatch<ExtDataControlManagerV1, Manager> for State {
    fn bind(
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ExtDataControlManagerV1>,
        _global: &Manager,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(client: Client, _global: &Manager) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ExtDataControlManagerV1, Manager> for State {
    fn request(
        state: &mut State,
        client: &Client,
        _manager: &ExtDataControlManagerV1,
        request: ext_data_control_manager_v1::Request,
        _data: &Manager,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            ext_data_control_manager_v1::Request::CreateDataSource { id } => {
                data_init.init(id, Offers::default());
            }
            ext_data_control_manager_v1::Request::GetDataDevice { id, .. } => {
                let inert = is_new_device_inert(state, client);
                let device = data_init.init(id, inert);
                add_device(state, client, inert, Device::Control(device));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Offers> for State {
    fn request(
        _state: &mut State,
        _client: &Client,
        source: &ExtDataControlSourceV1,
        request: ext_data_control_source_v1::Request,
        offers: &Offers,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let ext_data_control_source_v1::Request::Offer { mime_type } = request {
            if offers.lock().set_as.is_some() {
                source.post_error(
                    ext_data_control_source_v1::Error::InvalidOffer,
                    "a MIME type offered after the source was set as a selection",
                );
                return;
            }
            offers.add(mime_type);
        }
    }

    fn destroyed(
        state: &mut State,
        client: ClientId,
        source: &ExtDataControlSourceV1,
        _offers: &Offers,
    ) {
        source_destroyed(state, &client, &ClientSource::Control(source.clone()));
    }
}

impl Dispatch<ExtDataControlDeviceV1, IsInert> for State {
    fn request(
        state: &mut State,
        client: &Client,
        device: &ExtDataControlDeviceV1,
        request: ext_data_control_device_v1::Request,
        inert: &IsInert,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let (selection, source) = match request {
            ext_data_control_device_v1::Request::SetSelection { source } => {
                (Selection::Clipboard, source)
            }
            ext_data_control_device_v1::Request::SetPrimarySelection { source } => {
                (Selection::Primary, source)
            }
            _ => return,
        };
        let source = source.map(ClientSource::Control);
        if !set_controlled_selection(state, client, *inert, selection, source) {
            device.post_error(
                ext_data_control_device_v1::Error::UsedSource,
                "a source is set as a selection once only",
            );
        }
    }

    fn destroyed(
        state: &mut State,
        client: ClientId,
        device: &ExtDataControlDeviceV1,
        _inert: &IsInert,
    ) {
        remove_device(state, &client, &Device::Control(device.clone()));
    }
}

impl Dispatch<ExtDataControlOfferV1, SelectionOffer> for State {
    fn request(
        state: &mut State,
        client: &Client,
        _offer: &ExtDataControlOfferV1,
        request: ext_data_control_offer_v1::Request,
        offer: &SelectionOffer,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let ext_data_control_offer_v1::Request::Receive { mime_type, fd } = request {
            receive(state, client, offer, mime_type, fd);
        }
    }
}

/// The devices of `surface`'s client that carry a drag over it.
pub(crate) fn drag_devices<'a>(
    state: &'a State,
    surface: &WlSurface,
) -> impl Iterator<Item = &'a WlDataDevice> + use<'a> {
    let devices = match surface.client() {
        Some(client) => state.serving.selections.seat.devices_of(&client.id()),
        None => &[],
    };
    devices.iter().filter_map(|device| match device {
        Device::Data(device) => Some(device),
        Device::Primary(_) | Device::Control(_) => None,
    })
}
