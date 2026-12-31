//! The clipboard and the primary selection between a seat's X11 programs and its Wayland
//! programs, on Yuna's side: what each seat's X11 window manager posts of X11's selections
//! becomes the seat's Wayland selections, which Yuna holds itself (`selection/`), and what
//! Wayland's side sets, a client or an agent, becomes the manager's commands. `yuna-xwm/src/bridge.rs` holds
//! the X11 side, and tells the whole flow and its bounds.
//!
//! Yuna's loop never reads nor writes the data of X11, and never waits: a Wayland reader's pipe
//! goes to the manager with its command, and a pipe to a Wayland source is made, given to the
//! source, a client or Yuna's own writer of an agent's text, and its read end sent to the
//! manager. It counts the transfers to Wayland it passed on, so that a client's reads past its share
//! or the seat's bound ([`may_transfer`]) are refused here, never queued.

use yuna_types::SeatId;

use crate::selection::{Reader, SelectionOwner, X11Offer};
use crate::state::State;
use yuna_types::Selection;
use yuna_xwm::{Command, ManagerEvent};
use yuna_xwm::{TOO_MANY_TRANSFERS, WaylandReader, may_transfer};

impl super::X11Windows {
    /// Whether an Xwayland serves `seat`.
    pub(crate) fn serves(&self, seat: SeatId) -> bool {
        self.servers.values().any(|record| record.seat == seat)
    }
}

impl State {
    /// What Xwayland `server`'s manager posted of the seat's selections.
    pub(super) fn x11_selection_event(&mut self, server: u64, event: ManagerEvent) {
        if !self.x11.servers.contains_key(&server) {
            return;
        }
        match event {
            ManagerEvent::SelectionTaken {
                selection,
                owner,
                mime_types,
                wayland_serial,
            } => {
                // A Wayland client's selection newer than the manager knew of is the latest:
                // the manager takes X11's selection for it from that owner.
                let newer = self
                    .serving
                    .selections
                    .set_on_wayland(selection)
                    .is_some_and(|set| set.offered.is_some() && set.serial != wayland_serial);
                if newer {
                    return;
                }
                if mime_types.is_empty() {
                    self.clear_selection_from_x11(selection);
                } else {
                    let offer = X11Offer {
                        server,
                        selection,
                        owner,
                    };
                    self.hold_x11_selection(selection, mime_types, offer);
                }
            }
            ManagerEvent::SelectionDropped(selection) => {
                self.drop_x11_selection(selection, server);
            }
            ManagerEvent::ReadWayland {
                selection,
                mime_type,
                transfer,
                client,
            } => {
                let reader = Reader::X11 { server, client };
                let source = self.read_wayland_selection(selection, mime_type, reader);
                self.x11
                    .send(server, Command::WaylandData { transfer, source });
            }
            ManagerEvent::TransferToWaylandEnded(client) => {
                if let Some(record) = self.x11.servers.get_mut(&server) {
                    let running = &mut record.transfers_to_wayland;
                    if let Some(ended) = running.iter().position(|of| *of == client) {
                        running.swap_remove(ended);
                    }
                }
            }
            _ => {}
        }
    }

    /// Empties the seat's `selection` if Yuna holds it for an X11 owner of Xwayland `server`.
    fn drop_x11_selection(&mut self, selection: Selection, server: u64) {
        if let Some(SelectionOwner::X11 { offer, .. }) = self.selection_owner(selection)
            && offer.server == server
        {
            self.clear_selection_from_x11(selection);
        }
    }

    /// Xwayland `server`'s manager took charge: it is told the seat's Wayland selections that
    /// clients or agents set, still there, so that an X11 program started after a copy pastes
    /// it.
    pub(super) fn x11_selections_ready(&mut self, server: u64) {
        if !self.x11.servers.contains_key(&server) {
            return;
        }
        for selection in Selection::BOTH {
            let Some(set) = self.serving.selections.set_on_wayland(selection) else {
                continue;
            };
            let Some(offered) = set.offered else {
                continue;
            };
            self.x11.send(
                server,
                Command::OwnSelection {
                    selection,
                    serial: set.serial,
                    offered: Some(Box::new(offered)),
                },
            );
        }
    }

    /// Xwayland `server` is ending: the selections Yuna held for its X11 clients empty.
    pub(super) fn x11_selections_gone(&mut self, server: u64) {
        if !self.x11.servers.contains_key(&server) {
            return;
        }
        for selection in Selection::BOTH {
            self.drop_x11_selection(selection, server);
        }
    }

    /// Wayland's side emptied a selection Yuna held for an X11 owner: its manager is told, so
    /// that the owner loses it in X11 too, and no X11 program pastes what was cleared.
    pub(crate) fn x11_disown_selection(&mut self, offer: X11Offer) {
        self.x11.send(
            offer.server,
            Command::DisownSelection {
                selection: offer.selection,
                owner: offer.owner,
            },
        );
    }

    /// A Wayland client, or an agent through MCP's `clipboard get`, reads a selection Yuna holds
    /// for an X11 owner, as `mime_type`: `reader` goes to the owner's manager, unless its
    /// Xwayland is gone or too many run already ([`may_transfer`]); then it is told so, and its
    /// pipe closes.
    pub(crate) fn x11_send_selection(
        &mut self,
        offer: X11Offer,
        mime_type: String,
        reader: WaylandReader,
    ) {
        let Some(record) = self.x11.servers.get_mut(&offer.server) else {
            reader.end(Err("its Xwayland is gone"));
            return;
        };
        let client = reader.client();
        if !may_transfer(record.transfers_to_wayland.iter().copied(), &client) {
            tracing::debug!(
                seat = record.seat.0,
                "a Wayland client's read of an X11 selection is refused: too many transfers run"
            );
            reader.end(Err(TOO_MANY_TRANSFERS));
            return;
        }
        record.transfers_to_wayland.push(client);
        self.x11.send(
            offer.server,
            Command::SendToWayland {
                selection: offer.selection,
                owner: offer.owner,
                mime_type,
                reader: Box::new(reader),
            },
        );
    }

    /// The seat's `selection`, as Wayland's side sets it, changed: each Xwayland of the seat is
    /// told at the round's end, once however often it changed.
    pub(crate) fn x11_wayland_selection_changed(&mut self, selection: Selection) {
        let seat = self.seat_id();
        if self.x11.serves(seat) && !self.x11.wayland_changed.contains(&(seat, selection)) {
            self.x11.wayland_changed.push((seat, selection));
        }
    }

    /// Puts, for each Xwayland, the latest of its seat's Wayland selections that changed this
    /// round in its commands: what a client or an agent set, or none.
    pub(super) fn x11_selection_commands(&mut self) {
        for (seat, selection) in std::mem::take(&mut self.x11.wayland_changed) {
            let Some(set) = self.serving.selections.set_on_wayland(selection) else {
                continue;
            };
            let servers: Vec<u64> = self
                .x11
                .servers
                .iter()
                .filter(|(_, record)| record.seat == seat)
                .map(|(&server, _)| server)
                .collect();
            for server in servers {
                self.x11.send(
                    server,
                    Command::OwnSelection {
                        selection,
                        serial: set.serial,
                        offered: set.offered.clone().map(Box::new),
                    },
                );
            }
        }
    }
}
