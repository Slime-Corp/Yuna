use std::cell::Cell;
use std::collections::HashSet;

use super::*;

/// A core where the user did `serial` last, on `surface`.
struct FakeView {
    now: Duration,
    answered: Option<(Serial, ObjectId)>,
    gone: HashSet<ClientId>,
    last: Cell<u128>,
    is_random: bool,
}

impl ActivationView for FakeView {
    fn now(&self) -> Duration {
        self.now
    }

    fn answers_the_user(&self, serial: Serial, surface: &ObjectId) -> bool {
        self.answered == Some((serial, surface.clone()))
    }

    fn has_left(&self, client: &ClientId) -> bool {
        self.gone.contains(client)
    }

    fn new_token(&self) -> Option<Token> {
        self.last.set(self.last.get() + 1);
        self.is_random.then(|| Token(self.last.get()))
    }
}

fn view() -> FakeView {
    FakeView {
        now: Duration::from_secs(100),
        answered: None,
        gone: HashSet::new(),
        last: Cell::new(0),
        is_random: true,
    }
}

fn object(client: u64, id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(client, id, 1)
}

/// `client` asks a token of its object `id` with nothing set, and gets it.
fn ask(module: &mut Activation, view: &FakeView, client: u64, id: u32) -> Token {
    let given = module.handle_token_request(view, &object(client, id), TokenRequest::Commit);
    let Some(ActivationChange::Give { token, .. }) = given else {
        panic!("a token is given, not {given:?}");
    };
    module.object_destroyed(object(client, id).id());
    token
}

#[test]
fn a_token_is_valid_for_ten_seconds_when_it_answers_the_user() {
    let mut view = view();
    let surface = ObjectId::synthetic(1, 7);
    view.answered = Some((Serial(3), surface.clone()));
    let asked_with = |serial: Option<u32>, surface: Option<ObjectId>| {
        let mut module = Activation::default();
        let asked = object(1, 20);
        if let Some(serial) = serial.map(Serial) {
            module.handle_token_request(&view, &asked, TokenRequest::SetSerial { serial });
        }
        if let Some(surface) = surface {
            module.handle_token_request(&view, &asked, TokenRequest::SetSurface { surface });
        }
        let token = ask(&mut module, &view, 1, 20);
        module.take(&token.to_string()).expect("it is kept")
    };
    let origin = asked_with(Some(3), Some(surface.clone()));
    assert!(origin.is_valid_at(view.now));
    assert!(origin.is_valid_at(view.now + TOKEN_LIFETIME - Duration::from_nanos(1)));
    assert!(!origin.is_valid_at(view.now + TOKEN_LIFETIME));
    assert!(!asked_with(Some(4), Some(surface.clone())).is_valid_at(view.now));
    assert!(!asked_with(Some(3), None).is_valid_at(view.now));
    assert!(!asked_with(None, Some(surface)).is_valid_at(view.now));
}

#[test]
fn an_object_asks_one_token_and_then_ends_its_client() {
    let view = view();
    let mut module = Activation::default();
    let asked = object(1, 20);
    let given = module.handle_token_request(&view, &asked, TokenRequest::Commit);
    assert!(matches!(given, Some(ActivationChange::Give { .. })));
    let requests = [
        TokenRequest::SetSerial { serial: Serial(1) },
        TokenRequest::SetAppId {
            app_id: "a".to_owned(),
        },
        TokenRequest::SetSurface {
            surface: ObjectId::synthetic(1, 7),
        },
        TokenRequest::Commit,
    ];
    for request in requests {
        let refused = module.handle_token_request(&view, &asked, request.clone());
        let Some(ActivationChange::PostError(error)) = refused else {
            panic!("{request:?} is an error, not {refused:?}");
        };
        assert_eq!((&error.object, error.code), (asked.id(), 0));
    }
    // Its destruction is no error, and leaves nothing behind.
    assert_eq!(
        module.handle_token_request(&view, &asked, TokenRequest::Destroy),
        None
    );
    module.object_destroyed(asked.id());
    assert!(module.asked.is_empty());
}

#[test]
fn a_token_is_used_once_and_by_its_exact_text() {
    let view = view();
    let mut module = Activation::default();
    view.last.set(0xabc);
    let token = ask(&mut module, &view, 1, 20);
    let text = token.to_string();
    assert_eq!(text, "00000000000000000000000000000abd");
    for other in [
        "",
        "abd",
        "+0000000000000000000000000000abd",
        "00000000000000000000000000000ABD",
        "000000000000000000000000000000abd",
        "not a token",
    ] {
        assert_eq!(module.take(other), None, "{other:?}");
    }
    let surface = ObjectId::synthetic(2, 7);
    let activate = |module: &mut Activation| {
        module.handle_request(ActivationRequest::Activate {
            token: text.clone(),
            surface: surface.clone(),
        })
    };
    // By another client than the one that asked it.
    let first = activate(&mut module);
    assert!(
        matches!(&first, Some(ActivationChange::Activate { surface: it, .. }) if *it == surface)
    );
    assert_eq!(activate(&mut module), None);
    assert!(module.kept.is_empty());
}

#[test]
fn a_client_keeps_its_64_newest_tokens() {
    let view = view();
    let mut module = Activation::default();
    let other = ask(&mut module, &view, 2, 20);
    let tokens: Vec<Token> = (0..65).map(|_| ask(&mut module, &view, 1, 20)).collect();
    assert_eq!(module.take(&tokens[0].to_string()), None);
    assert!(module.take(&tokens[1].to_string()).is_some());
    assert!(module.take(&tokens[64].to_string()).is_some());
    assert!(module.take(&other.to_string()).is_some());
}

#[test]
fn the_oldest_tokens_of_clients_gone_go_first() {
    let mut view = view();
    let mut module = Activation::default();
    let living = ask(&mut module, &view, 1, 20);
    let mut of_gone = Vec::new();
    // Five clients in turn, 64 tokens each, so that every client has old ones and new ones.
    for _ in 0..64 {
        for client in 2..7 {
            view.now += Duration::from_millis(1);
            of_gone.push(ask(&mut module, &view, client, 20));
        }
    }
    view.gone.extend((2..7).map(ClientId::synthetic));
    ask(&mut module, &view, 1, 20);
    let past = of_gone.len() - MAX_KEPT_TOKENS_OF_CLIENTS_GONE;
    for (at, token) in of_gone.iter().enumerate() {
        let is_kept = module.take(&token.to_string()).is_some();
        assert_eq!(is_kept, at >= past, "the token asked {at}th");
    }
    assert!(module.take(&living.to_string()).is_some());
}

#[test]
fn without_anything_random_a_token_is_given_that_does_nothing() {
    let mut view = view();
    view.is_random = false;
    let mut module = Activation::default();
    let token = ask(&mut module, &view, 1, 20);
    assert_eq!(module.take(&token.to_string()), None);
    assert!(module.kept.is_empty());
}
