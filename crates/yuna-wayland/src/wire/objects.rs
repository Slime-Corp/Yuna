//! The objects of one client, by their numbers.
//!
//! A client numbers those it makes from 1, and the server its own from [`FIRST_SERVER_ID`]. A client
//! takes a number that is free again, or the one after the highest it ever used: a gap is refused. So a
//! table is as long as the most numbers that its client used at once.

use super::client::ClientId;
use super::interface::Interface;

/// The first number of the objects that the server makes.
pub(crate) const FIRST_SERVER_ID: u32 = 0xff00_0000;

/// The highest place in each of the two tables, as in libwayland. A lower one would end programs that
/// lose objects slowly, which other compositors serve.
const LAST_PLACE: u32 = 0x00f0_0000;

/// An object of a client. It never names another one, even once its number is used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId {
    client: ClientId,
    number: u32,
    /// How many objects its client had before it.
    serial: u64,
}

impl ObjectId {
    /// Its client.
    pub fn client(self) -> ClientId {
        self.client
    }

    /// Its number on the wire, which its client uses again once the object has ended.
    pub fn number(self) -> u32 {
        self.number
    }

    /// Whether the client made it, and so gave it its number.
    pub(crate) fn is_the_clients(self) -> bool {
        self.number < FIRST_SERVER_ID
    }
}

/// An object that lives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Object {
    pub interface: &'static Interface,
    pub version: u32,
    serial: u64,
}

/// The client may not give this number to a new object: it is used, leaves a gap, or is not one of its own.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NumberRefused;

/// The server's table is full.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TableFull;

#[derive(Debug)]
pub(crate) struct Objects {
    client: ClientId,
    /// Each object that the client made, at its number less 1.
    of_client: Vec<Option<Object>>,
    /// Each that the server made, at its number less [`FIRST_SERVER_ID`].
    of_server: Vec<Option<Object>>,
    /// The places free in `of_server`.
    free: Vec<u32>,
    next_serial: u64,
}

/// Where a number is: in which table, at which place.
enum Place {
    Client(usize),
    Server(usize),
}

impl Place {
    fn of(number: u32) -> Option<Self> {
        match number.checked_sub(FIRST_SERVER_ID) {
            Some(place) => Some(Self::Server(place as usize)),
            None => Some(Self::Client(number.checked_sub(1)? as usize)),
        }
    }
}

impl Objects {
    pub fn new(client: ClientId) -> Self {
        Self {
            client,
            of_client: Vec::new(),
            of_server: Vec::new(),
            free: Vec::new(),
            next_serial: 0,
        }
    }

    /// Whether the client may give this number to a new object.
    pub fn accepts(&self, number: u32) -> bool {
        self.free_place(number).is_some()
    }

    /// The place of a number that the client may use: free, or the one after the last.
    fn free_place(&self, number: u32) -> Option<usize> {
        let place = number.checked_sub(1).filter(|_| number <= LAST_PLACE)? as usize;
        match self.of_client.get(place) {
            Some(object) => object.is_none(),
            None => place == self.of_client.len(),
        }
        .then_some(place)
    }

    /// Adds the object that the client makes under `number`.
    pub fn insert(
        &mut self,
        number: u32,
        interface: &'static Interface,
        version: u32,
    ) -> Result<ObjectId, NumberRefused> {
        let Some(place) = self.free_place(number) else {
            return Err(NumberRefused);
        };
        if place == self.of_client.len() {
            self.of_client.push(None);
        }
        let (id, object) = self.object(number, interface, version);
        self.of_client[place] = Some(object);
        Ok(id)
    }

    /// Adds an object that the server makes, under a number that is free.
    pub fn create(
        &mut self,
        interface: &'static Interface,
        version: u32,
    ) -> Result<ObjectId, TableFull> {
        let place = match self.free.pop() {
            Some(place) => place,
            None => {
                let place = u32::try_from(self.of_server.len()).map_err(|_| TableFull)?;
                if place > LAST_PLACE {
                    return Err(TableFull);
                }
                self.of_server.push(None);
                place
            }
        };
        let (id, object) = self.object(FIRST_SERVER_ID + place, interface, version);
        self.of_server[place as usize] = Some(object);
        Ok(id)
    }

    fn object(
        &mut self,
        number: u32,
        interface: &'static Interface,
        version: u32,
    ) -> (ObjectId, Object) {
        let serial = self.next_serial;
        self.next_serial += 1;
        let id = ObjectId {
            client: self.client,
            number,
            serial,
        };
        (
            id,
            Object {
                interface,
                version: interface.nearest(version),
                serial,
            },
        )
    }

    /// The object that has this number now.
    pub fn at(&self, number: u32) -> Option<(ObjectId, Object)> {
        let object = match Place::of(number)? {
            Place::Client(place) => self.of_client.get(place),
            Place::Server(place) => self.of_server.get(place),
        };
        let object = (*object?)?;
        Some((self.id(number, object), object))
    }

    /// The object, if it still lives.
    pub fn get(&self, id: ObjectId) -> Option<Object> {
        let (living, object) = self.at(id.number)?;
        (living == id).then_some(object)
    }

    /// Ends the object. The object as it was, unless it had ended already.
    pub fn remove(&mut self, id: ObjectId) -> Option<Object> {
        let object = self.get(id)?;
        match Place::of(id.number)? {
            Place::Client(place) => self.of_client[place] = None,
            Place::Server(place) => {
                self.of_server[place] = None;
                self.free.push(id.number - FIRST_SERVER_ID);
            }
        }
        Some(object)
    }

    /// Every object that lives, by number.
    pub fn iter(&self) -> impl Iterator<Item = (ObjectId, Object)> {
        let of_client = (1..).zip(&self.of_client);
        let of_server = (FIRST_SERVER_ID..).zip(&self.of_server);
        of_client
            .chain(of_server)
            .filter_map(|(number, object)| object.map(|object| (self.id(number, object), object)))
    }

    fn id(&self, number: u32, object: Object) -> ObjectId {
        ObjectId {
            client: self.client,
            number,
            serial: object.serial,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::wayland::{wl_callback, wl_registry};

    fn objects() -> Objects {
        Objects::new(ClientId::for_test(0))
    }

    /// libwayland's `map_insert_new`: each side counts from its own first number.
    #[test]
    fn each_side_counts_from_its_own_first_number() {
        let mut objects = objects();
        let first = objects.insert(1, wl_registry::INTERFACE, 1).unwrap();
        assert_eq!(first.number(), 1);
        let of_server = objects.create(wl_callback::INTERFACE, 1).unwrap();
        assert_eq!(of_server.number(), FIRST_SERVER_ID);
        assert_eq!(
            objects.create(wl_callback::INTERFACE, 1).unwrap().number(),
            FIRST_SERVER_ID + 1
        );
        assert!(
            objects
                .get(first)
                .unwrap()
                .interface
                .is(wl_registry::INTERFACE)
        );
        assert!(
            objects
                .get(of_server)
                .unwrap()
                .interface
                .is(wl_callback::INTERFACE)
        );
    }

    /// libwayland's `map_insert_at`, and its refusals.
    #[test]
    fn a_client_leaves_no_gap_and_takes_no_number_used() {
        let mut objects = objects();
        assert!(objects.insert(0, wl_callback::INTERFACE, 1).is_err());
        assert!(objects.insert(2, wl_callback::INTERFACE, 1).is_err());
        assert!(objects.insert(1, wl_callback::INTERFACE, 1).is_ok());
        assert!(objects.insert(1, wl_callback::INTERFACE, 1).is_err());
        assert!(objects.insert(2, wl_callback::INTERFACE, 1).is_ok());
        assert!(
            objects
                .insert(FIRST_SERVER_ID, wl_callback::INTERFACE, 1)
                .is_err()
        );
        assert!(objects.insert(u32::MAX, wl_callback::INTERFACE, 1).is_err());
    }

    /// libwayland's `map_remove`: a number that is free is used again, the last one first.
    #[test]
    fn a_number_free_is_used_again_and_the_old_object_stays_ended() {
        let mut objects = objects();
        let made: Vec<_> = (0..3)
            .map(|_| objects.create(wl_callback::INTERFACE, 1).unwrap())
            .collect();
        objects.remove(made[0]).unwrap();
        objects.remove(made[1]).unwrap();
        assert!(objects.remove(made[1]).is_none());
        let again = objects.create(wl_registry::INTERFACE, 1).unwrap();
        assert_eq!(again.number(), made[1].number());
        assert!(objects.get(made[1]).is_none());
        assert!(objects.remove(made[1]).is_none());
        assert!(objects.get(again).is_some());

        let of_client = objects.insert(1, wl_callback::INTERFACE, 1).unwrap();
        objects.remove(of_client).unwrap();
        assert_ne!(
            objects.insert(1, wl_callback::INTERFACE, 1).unwrap(),
            of_client
        );
    }

    /// libwayland's `resource_destroy_iteration` and `map_iter_empty`.
    #[test]
    fn every_object_that_lives_is_listed_by_number() {
        let mut objects = objects();
        assert_eq!(objects.iter().count(), 0);
        objects.create(wl_callback::INTERFACE, 1).unwrap();
        let first = objects.insert(1, wl_callback::INTERFACE, 1).unwrap();
        objects.insert(2, wl_callback::INTERFACE, 1).unwrap();
        objects.remove(first).unwrap();
        let numbers: Vec<_> = objects.iter().map(|(id, _)| id.number()).collect();
        assert_eq!(numbers, [2, FIRST_SERVER_ID]);
    }
}
