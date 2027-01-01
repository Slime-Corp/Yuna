//! What a message of a walk costs on Yuna's former client of D-Bus and on `uwui-dbus`: one of them, one kind of message,
//! a number of them. `references/dbus/cost.sh` runs it under valgrind and gives the cost of one.

use std::hint::black_box;

use uwui_dbus::{Body, Message, ObjectPath, Variant};
use yuna_dbus_reference::replaced;
use zbus::wire::{OwnedObjectPath, OwnedVariant};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const NODE: &str = "/org/a11y/atspi/accessible/1234";

/// An application's reply with `body`, as the bus gives it.
fn reply(body: Result<Body, uwui_dbus::MessageError>) -> Vec<u8> {
    let mut call = Message::method_call(":1.7", NODE, ACCESSIBLE, "Get", Body::empty());
    call.serial = 7;
    call.sender = Some(":1.2".to_owned());
    let mut reply = Message::method_return(&call, body.expect("a body"));
    reply.sender = Some(":1.7".to_owned());
    reply.encode(9).expect("written")
}

/// Asks for a node's role, `count` times.
fn ask(client: &str, count: u32) {
    for serial in 1..=count {
        let bytes = if client == "uwui" {
            Message::method_call(":1.7", NODE, ACCESSIBLE, "GetRole", Body::empty())
                .encode(serial)
                .ok()
        } else {
            let body = replaced::Body::empty();
            replaced::Message::method_call(":1.7", NODE, ACCESSIBLE, "GetRole", body)
                .encode(serial)
                .ok()
        };
        black_box(bytes.expect("written"));
    }
}

/// Reads `$bytes` `$count` times, its body too, as the client's own type.
macro_rules! read {
    ($client:ident, $count:ident, $bytes:expr, $signature:literal, $old:ty, $new:ty) => {{
        let bytes = $bytes;
        for _ in 0..$count {
            if $client == "uwui" {
                let message = Message::decode(black_box(&bytes)).expect("read");
                black_box(message.body::<($new,)>().expect("its body"));
            } else {
                let message = replaced::Message::decode(black_box(&bytes)).expect("read");
                black_box(message.body::<$old>($signature).expect("its body"));
            }
        }
    }};
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [client, kind, count] = &arguments[..] else {
        panic!("cost former|uwui ask|role|state|name|children COUNT");
    };
    let count: u32 = count.parse().expect("a number");
    let client = client.as_str();
    match kind.as_str() {
        "ask" => ask(client, count),
        "role" => read!(client, count, reply(Body::new((43_u32,))), "u", u32, u32),
        "state" => {
            let states = reply(Body::new((vec![1_u32 << 8, 1 << 3],)));
            read!(client, count, states, "au", Vec<u32>, Vec<u32>);
        }
        "name" => {
            let name = reply(Body::new((Variant::new("Save the file"),)));
            read!(client, count, name, "v", OwnedVariant, Variant);
        }
        "children" => {
            let child = |n: u32| {
                let path = format!("/org/a11y/atspi/accessible/{n}");
                (":1.7".to_owned(), ObjectPath::new(path).expect("a path"))
            };
            let children = reply(Body::new(((0..100).map(child).collect::<Vec<_>>(),)));
            read!(
                client,
                count,
                children,
                "a(so)",
                Vec<(String, OwnedObjectPath)>,
                Vec<(String, ObjectPath)>
            );
        }
        other => panic!("no message is {other}"),
    }
}
