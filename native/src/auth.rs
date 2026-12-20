//! Proving to each other that both sides know the password, without the server learning it.
//!
//! The server relays everything between the two machines before they are connected, so it must be assumed to read and
//! change all of it. SPAKE2 turns the short password into a strong shared key; somebody in the middle gets exactly one
//! guess per attempt and nothing to test guesses on afterwards. The key then authenticates the descriptions of the
//! WebRTC connection, which contain the fingerprints of the certificates used for encryption.
//!
//! The messages travel in fields that every server relays (at most 64 characters):
//!
//! ```text
//! viewer: connect          password = "pake1.p." + A    ("pake1.r.": the session token instead of the password)
//! host:   connect-response code     = "pake1."   + B
//! viewer: connect          password = "pake1.c." + proof that it has the key
//! host:   connect-response ok, or bad_password
//! host:   signal           offer  + proof that it has the key, for exactly this offer
//! viewer: signal           answer + proof for exactly this answer to this offer
//! ```
//!
//! Versions before 0.4 send the password itself.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};

const PREFIX: &str = "pake1.";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Secret {
    /// What the user typed
    Password,
    /// The token of a session to resume
    Token,
}

impl Secret {
    /// Different names, so that a message for one cannot be used for the other
    fn ids(self, viewer: &str, host: &str) -> (Identity, Identity) {
        let what = match self {
            Secret::Password => "password",
            Secret::Token => "token",
        };
        let id = |role, id| Identity::new(format!("uniview 1 {what} {role} {id}").as_bytes());
        (id("viewer", viewer), id("host", host))
    }

    fn letter(self) -> &'static str {
        match self {
            Secret::Password => "p.",
            Secret::Token => "r.",
        }
    }
}

/// A "connect" message as seen by the host
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Request<'a> {
    Start(Secret, &'a str),
    Confirm(&'a str),
    /// The password itself, from a version before 0.4
    Plain(&'a str),
}

pub fn parse(password: &str) -> Request<'_> {
    let Some(rest) = password.strip_prefix(PREFIX) else { return Request::Plain(password) };
    match rest.split_at_checked(2) {
        Some(("p.", m)) => Request::Start(Secret::Password, m),
        Some(("r.", m)) => Request::Start(Secret::Token, m),
        Some(("c.", m)) => Request::Confirm(m),
        _ => Request::Confirm(""), // never right
    }
}

/// The viewer after its first message
pub struct Viewer(Spake2<Ed25519Group>);

impl Viewer {
    /// Returns the state and the "password" to send.
    pub fn start(what: Secret, secret: &str, viewer: &str, host: &str) -> (Self, String) {
        let (a, b) = what.ids(viewer, host);
        let (state, msg) = Spake2::<Ed25519Group>::start_a(&Password::new(secret), &a, &b);
        (Self(state), format!("{PREFIX}{}{}", what.letter(), URL_SAFE_NO_PAD.encode(msg)))
    }

    /// Whether this code of a "connect-response" continues the exchange
    pub fn is_reply(code: &str) -> bool {
        code.starts_with(PREFIX)
    }

    /// Returns the key and the next "password" to send.
    pub fn finish(self, code: &str) -> Option<(Key, String)> {
        let msg = URL_SAFE_NO_PAD.decode(code.strip_prefix(PREFIX)?).ok()?;
        let key = Key(self.0.finish(&msg).ok()?);
        let proof = format!("{PREFIX}c.{}", key.proof("viewer", &[]));
        Some((key, proof))
    }
}

/// The host's answer to a `Request::Start`: the key it expects, and the "code" to send. Both sides have the same key
/// only if they used the same secret, which `Key::confirmed` finds out.
pub fn host(what: Secret, secret: &str, viewer: &str, host: &str, msg: &str) -> Option<(Key, String)> {
    let msg = URL_SAFE_NO_PAD.decode(msg).ok()?;
    let (a, b) = what.ids(viewer, host);
    let (state, reply) = Spake2::<Ed25519Group>::start_b(&Password::new(secret), &a, &b);
    Some((Key(state.finish(&msg).ok()?), format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(reply))))
}

/// Shared by the two machines, and by nobody else
#[derive(Clone)]
pub struct Key(Vec<u8>);

impl Key {
    /// `about` tells the proofs apart, so that none can pass for another.
    fn mac(&self, about: &str, parts: &[&str]) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("any length is fine");
        for part in std::iter::once(&about).chain(parts) {
            mac.update(&(part.len() as u64).to_le_bytes());
            mac.update(part.as_bytes());
        }
        mac
    }

    fn proof(&self, about: &str, parts: &[&str]) -> String {
        URL_SAFE_NO_PAD.encode(self.mac(about, parts).finalize().into_bytes())
    }

    fn check(&self, about: &str, parts: &[&str], proof: &str) -> bool {
        URL_SAFE_NO_PAD.decode(proof).is_ok_and(|p| self.mac(about, parts).verify_slice(&p).is_ok())
    }

    /// The viewer has the same key.
    pub fn confirmed(&self, proof: &str) -> bool {
        self.check("viewer", &[], proof)
    }

    pub fn sign_offer(&self, offer: &str) -> String {
        self.proof("offer", &[offer])
    }

    pub fn check_offer(&self, offer: &str, proof: &str) -> bool {
        self.check("offer", &[offer], proof)
    }

    pub fn sign_answer(&self, offer: &str, answer: &str) -> String {
        self.proof("answer", &[offer, answer])
    }

    pub fn check_answer(&self, offer: &str, answer: &str, proof: &str) -> bool {
        self.check("answer", &[offer, answer], proof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: &str = "111111111";
    const H: &str = "222222222";

    /// (key of the viewer, key of the host, proof of the viewer)
    fn exchange(typed: &str, real: &str, what: (Secret, Secret), ids: [&str; 4]) -> (Key, Key, String) {
        let (v, first) = Viewer::start(what.0, typed, ids[0], ids[1]);
        assert!(first.len() <= 64, "servers cut off longer ones");
        let Request::Start(_, msg) = parse(&first) else { panic!("{first}") };
        let (hk, reply) = host(what.1, real, ids[2], ids[3], msg).unwrap();
        assert!(reply.len() <= 64 && Viewer::is_reply(&reply));
        let (vk, last) = v.finish(&reply).unwrap();
        assert!(last.len() <= 64);
        assert!(![&first, &reply, &last].iter().any(|m| m.contains(typed)));
        let Request::Confirm(proof) = parse(&last) else { panic!("{last}") };
        (vk, hk, proof.into())
    }

    #[test]
    fn only_the_right_password_for_the_right_machines() {
        use Secret::*;
        let ok = |typed, real, what, ids| {
            let (_, hk, proof) = exchange(typed, real, what, ids);
            hk.confirmed(&proof)
        };
        let ids = [V, H, V, H];
        assert!(ok("abc234", "abc234", (Secret::Password, Secret::Password), ids));
        assert!(ok("abc234", "abc234", (Token, Token), ids));
        assert!(!ok("abc235", "abc234", (Secret::Password, Secret::Password), ids));
        assert!(!ok("abc234", "abc234", (Token, Secret::Password), ids), "a message for one purpose used for the other");
        // The server pretends that the viewer or the host is another machine
        assert!(!ok("abc234", "abc234", (Secret::Password, Secret::Password), [V, H, "333333333", H]));
        assert!(!ok("abc234", "abc234", (Secret::Password, Secret::Password), [V, "333333333", V, H]));
    }

    #[test]
    fn changed_descriptions_are_noticed() {
        let (vk, hk, proof) = exchange("abc234", "abc234", (Secret::Password, Secret::Password), [V, H, V, H]);
        let offer = hk.sign_offer("offer");
        assert!(vk.check_offer("offer", &offer));
        assert!(!vk.check_offer("other", &offer) && !vk.check_offer("offer", "") && !vk.check_offer("offer", &proof));
        let answer = vk.sign_answer("offer", "answer");
        assert!(hk.check_answer("offer", "answer", &answer));
        assert!(!hk.check_answer("offer", "other", &answer) && !hk.check_answer("other", "answer", &answer));
        assert!(!hk.check_answer("offe", "ranswer", &answer));
        // Another attempt has another key
        let (vk2, ..) = exchange("abc234", "abc234", (Secret::Password, Secret::Password), [V, H, V, H]);
        assert!(!vk2.check_offer("offer", &offer));
    }

    #[test]
    fn nonsense_is_refused() {
        assert_eq!(parse("abc234"), Request::Plain("abc234"));
        for m in ["", "x", "AAAA", "!!!!", &"A".repeat(44), &"_".repeat(44)] {
            assert!(host(Secret::Password, "abc234", V, H, m).is_none(), "{m}");
            let (v, _) = Viewer::start(Secret::Password, "abc234", V, H);
            assert!(v.finish(&format!("{PREFIX}{m}")).is_none(), "{m}");
        }
        for m in ["pake1.", "pake1.c.", "pake1.é", "pake1.c.AAAA"] {
            let Request::Confirm(proof) = parse(m) else { panic!("{m}") };
            assert!(!Key(vec![1; 32]).confirmed(proof));
        }
    }
}
