//! What each client writes of the same message: the same bytes, or a refusal by both.

mod both;

use both::{bodies, messages, names, texts};
use proptest::prelude::*;
use yuna_dbus_reference::{Reading, replaced};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Every shape of body that Yuna sends, in every kind of message, under names of which some break the rules. What was
    /// written is then read the same by each client.
    #[test]
    fn the_same_message_goes_in_the_same_bytes(
        names in names(),
        texts in texts(),
        numbers in proptest::collection::vec(any::<u32>(), 0..6),
        fraction in any::<f64>(),
        flags in 0_u8..8,
        serial in 0_u32..3,
    ) {
        for body in bodies(&texts, &numbers, fraction) {
            for message in messages(&names, &body, flags) {
                let replaced = message.replaced.encode(serial);
                let uwui = message.uwui.encode(serial);
                match (&replaced, &uwui) {
                    (Ok(old), Ok(new)) => {
                        prop_assert_eq!(old.escape_ascii().to_string(), new.escape_ascii().to_string());
                        let old = replaced::Message::decode(new).expect("read by the former client");
                        let new = uwui_dbus::Message::decode(new).expect("read by uwui's");
                        prop_assert_eq!(Reading::of_replaced(&old), Reading::of_uwui(&new));
                    }
                    (Err(_), Err(_)) => {}
                    _ => prop_assert!(false, "one alone refuses: {:?}, {:?}", replaced, uwui),
                }
            }
        }
    }
}
