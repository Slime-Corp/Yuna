//! A client that writes and reads its messages as bytes, right or wrong.

use std::io::{IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;

use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};

/// An event as it came.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Event {
    pub object: u32,
    pub opcode: u16,
    pub body: Vec<u8>,
}

impl Event {
    pub fn word(&self, at: usize) -> u32 {
        let bytes = self.body[at * 4..at * 4 + 4].try_into();
        u32::from_ne_bytes(bytes.expect("four bytes"))
    }

    /// The text whose length is the word at `at`.
    pub fn text(&self, at: usize) -> String {
        let length = self.word(at) as usize;
        let start = at * 4 + 4;
        String::from_utf8(self.body[start..start + length - 1].to_vec()).expect("UTF-8")
    }
}

pub struct RawClient {
    pub stream: UnixStream,
    received: Vec<u8>,
    pub descriptors: Vec<OwnedFd>,
    /// Whether the server closed its side.
    pub closed: bool,
}

impl RawClient {
    /// A client, and the server's end of its connection.
    pub fn pair() -> (Self, OwnedFd) {
        let (ours, theirs) = UnixStream::pair().expect("a pair of sockets");
        ours.set_nonblocking(true).expect("not blocking");
        let client = Self {
            stream: ours,
            received: Vec::new(),
            descriptors: Vec::new(),
            closed: false,
        };
        (client, theirs.into())
    }

    pub fn send(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).expect("room in the socket");
    }

    pub fn send_with(&mut self, bytes: &[u8], descriptors: &[BorrowedFd<'_>]) {
        // More than a server takes at once: a client may send them.
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(40))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        assert!(control.push(SendAncillaryMessage::ScmRights(descriptors)));
        let bytes = [IoSlice::new(bytes)];
        sendmsg(
            self.stream.as_fd(),
            &bytes,
            &mut control,
            SendFlags::empty(),
        )
        .expect("sent");
    }

    /// Every event that waits.
    pub fn events(&mut self) -> Vec<Event> {
        let mut chunk = [0; 65536];
        loop {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(28))];
            let mut control = RecvAncillaryBuffer::new(&mut space);
            let read = recvmsg(
                self.stream.as_fd(),
                &mut [IoSliceMut::new(&mut chunk)],
                &mut control,
                RecvFlags::CMSG_CLOEXEC,
            );
            for message in control.drain() {
                if let RecvAncillaryMessage::ScmRights(descriptors) = message {
                    self.descriptors.extend(descriptors);
                }
            }
            match read {
                Ok(read) if read.bytes > 0 => {
                    self.received.extend(&chunk[..read.bytes]);
                }
                Err(rustix::io::Errno::AGAIN) => break,
                // A reset too: the server left bytes unread.
                Ok(_) | Err(_) => {
                    self.closed = true;
                    break;
                }
            }
        }
        let mut events = Vec::new();
        while self.received.len() >= 8 {
            let word = |at: usize| {
                u32::from_ne_bytes(self.received[at..at + 4].try_into().expect("four bytes"))
            };
            let (object, second) = (word(0), word(4));
            let size = (second >> 16) as usize;
            assert!(
                size >= 8 && size.is_multiple_of(4),
                "an event of {size} bytes"
            );
            if self.received.len() < size {
                break;
            }
            events.push(Event {
                object,
                opcode: (second & 0xffff) as u16,
                body: self.received[8..size].to_vec(),
            });
            self.received.drain(..size);
        }
        events
    }
}

/// A message, its size right.
pub fn message(object: u32, opcode: u16, body: &[u8]) -> Vec<u8> {
    let size = u16::try_from(8 + body.len()).expect("a size of 16 bits");
    sized(object, opcode, size, body)
}

/// A message whose header says `size`, whatever it holds.
pub fn sized(object: u32, opcode: u16, size: u16, body: &[u8]) -> Vec<u8> {
    let mut bytes = words(&[object, u32::from(size) << 16 | u32::from(opcode)]);
    bytes.extend(body);
    bytes
}

pub fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_ne_bytes()).collect()
}

/// A text as the wire carries it: its length, its bytes, its zero, and what fills the last word.
pub fn text(text: &str) -> Vec<u8> {
    let mut bytes = words(&[u32::try_from(text.len() + 1).expect("a length of 32 bits")]);
    bytes.extend(text.as_bytes());
    bytes.push(0);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

/// `wl_display.sync`.
pub fn sync(callback: u32) -> Vec<u8> {
    message(1, 0, &words(&[callback]))
}

/// `wl_display.get_registry`.
pub fn get_registry(registry: u32) -> Vec<u8> {
    message(1, 1, &words(&[registry]))
}

/// `wl_registry.bind`.
pub fn bind(registry: u32, global: u32, interface: &str, version: u32, object: u32) -> Vec<u8> {
    let mut body = words(&[global]);
    body.extend(text(interface));
    body.extend(words(&[version, object]));
    message(registry, 0, &body)
}

/// A file that holds `content`, to tell which descriptor came.
pub fn file(content: &str) -> OwnedFd {
    let (reader, mut writer) = std::io::pipe().expect("a pipe");
    writer
        .write_all(content.as_bytes())
        .expect("room in the pipe");
    reader.into()
}

pub fn content(descriptor: OwnedFd) -> String {
    let mut content = String::new();
    std::fs::File::from(descriptor)
        .read_to_string(&mut content)
        .expect("a pipe that ends");
    content
}
