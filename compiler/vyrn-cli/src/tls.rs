//! TLS for the embedded engine: the client every `https://` request shares
//! ([`Clients`]), and the sessions a module opens through `vyrn_wait.tls`, which
//! `std/tls` packs ([`crate::wire`]). A session turns bytes into bytes and
//! touches no socket, so every operation is done when it starts; the module moves
//! what it answers over a connection of `std/net`. `vyrn-codegen`'s `wasi_tls.c`
//! does the same for a native binary.
//!
//! - `client` a name and the PEM roots to trust, none for the web's: `ok` and the
//!   session's number.
//! - `step` a number, the most bytes to answer, the bytes that came and the bytes
//!   to send: `ok`, `shakes`, `open` or `ended`, the bytes that were said, and the
//!   ones to put on the wire.
//! - `end` a number: a `step` that says this side sends no more.
//! - `close` a number.
//!
//! A failure is `error`, a word, the reason, and the bytes that tell the other
//! side.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection};
use vyrn_frontend::session::locked;

use crate::sockets::{refusal, reply};

/// The TLS clients of one run, each built by the first that needs it: rustls keeps
/// in one what makes the next handshake with a server short.
pub struct Clients {
    /// DER certificates trusted beside `webpki-root-certs`: only a test harness
    /// adds one ([`crate::wasmrun::Run::test_roots`]).
    extra: Vec<Vec<u8>>,
    /// By the PEM roots each trusts, "" for the web's.
    built: Mutex<HashMap<String, Arc<ClientConfig>>>,
}

impl Clients {
    pub fn new(extra: Vec<Vec<u8>>) -> Clients {
        Clients {
            extra,
            built: Mutex::default(),
        }
    }

    /// The client that trusts the certificates of `pem` and no others, or the
    /// web's roots where it is empty.
    pub fn trusting(&self, pem: &str) -> Result<Arc<ClientConfig>, String> {
        let mut built = locked(&self.built);
        if let Some(c) = built.get(pem) {
            return Ok(Arc::clone(c));
        }
        let mut roots = rustls::RootCertStore::empty();
        if pem.is_empty() {
            let web = webpki_root_certs::TLS_SERVER_ROOT_CERTS;
            roots.add_parsable_certificates(web.iter().cloned());
            for der in &self.extra {
                let der = CertificateDer::from(der.clone());
                roots.add(der).map_err(|e| e.to_string())?;
            }
        } else {
            for c in CertificateDer::pem_slice_iter(pem.as_bytes()) {
                let added = c.map(|c| roots.add(c));
                if !matches!(added, Ok(Ok(()))) {
                    roots = rustls::RootCertStore::empty();
                    break;
                }
            }
            if roots.is_empty() {
                return Err("the roots are no PEM certificates".to_string());
            }
        }
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let config = Arc::new(config);
        built.insert(pem.to_string(), Arc::clone(&config));
        Ok(config)
    }
}

/// Whether `e` says that the server's certificate does not verify.
pub fn untrusted(e: &rustls::Error) -> bool {
    matches!(
        e,
        rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented
    )
}

struct Session {
    conn: ClientConnection,
    /// What was said and the module did not take yet.
    plain: Vec<u8>,
    /// What a cancelled step did not hand over.
    back: Vec<u8>,
    ended: bool,
}

impl Session {
    /// Takes in the bytes `came` and puts `said` on the way.
    fn feed(&mut self, mut came: &[u8], said: &[u8]) -> Result<(), rustls::Error> {
        while !came.is_empty() && !self.ended {
            if self.conn.read_tls(&mut came).is_err() {
                break;
            }
            let state = self.conn.process_new_packets()?;
            let from = self.plain.len();
            self.plain.resize(from + state.plaintext_bytes_to_read(), 0);
            // The state says that these bytes are here.
            let _ = self.conn.reader().read_exact(&mut self.plain[from..]);
            self.ended = state.peer_has_closed();
        }
        // No buffer has a limit, so a write takes all.
        let _ = self.conn.writer().write_all(said);
        Ok(())
    }

    /// The bytes to put on the wire.
    fn out(&mut self) -> Vec<u8> {
        let mut out = std::mem::take(&mut self.back);
        while self.conn.wants_write() {
            let _ = self.conn.write_tls(&mut out);
        }
        out
    }
}

/// One module's sessions.
#[derive(Default)]
pub struct Sessions {
    next: u64,
    open: HashMap<u64, Session>,
}

impl Sessions {
    /// Answers the operation that `packed` names, and the session it was on.
    pub fn call(&mut self, clients: &Clients, packed: &[u8]) -> (Vec<u8>, u64) {
        let f = crate::wire::fields(packed).unwrap_or_default();
        let at = |k: usize| f.get(k).copied().unwrap_or_default();
        let text = |k: usize| String::from_utf8_lossy(at(k));
        if at(0) == b"client" {
            return (self.client(clients, &text(1), &text(2)), 0);
        }
        let n: u64 = text(1).parse().unwrap_or(0);
        let Some(s) = self.open.get_mut(&n) else {
            return (refusal("closed", "the session is closed"), 0);
        };
        let (most, came, said) = match at(0) {
            b"step" => (text(2).parse().unwrap_or(0), at(3), at(4)),
            b"end" => {
                s.conn.send_close_notify();
                (0, &b""[..], &b""[..])
            }
            _ => {
                self.open.remove(&n);
                return (reply(&[b"ok"]), 0);
            }
        };
        if let Err(e) = s.feed(came, said) {
            let word = match untrusted(&e) {
                true => "untrusted",
                false => "other",
            };
            let why = e.to_string();
            let r = reply(&[b"error", word.as_bytes(), why.as_bytes(), &s.out()]);
            return (r, 0);
        }
        let k = s.plain.len().min(most);
        let state: &[u8] = match () {
            () if s.ended && k == s.plain.len() => b"ended",
            () if s.conn.is_handshaking() => b"shakes",
            () => b"open",
        };
        let out = s.out();
        let r = reply(&[b"ok", state, &s.plain[..k], &out]);
        s.plain.drain(..k);
        (r, n)
    }

    fn client(&mut self, clients: &Clients, name: &str, pem: &str) -> Vec<u8> {
        let config = match clients.trusting(pem) {
            Ok(c) => c,
            Err(e) => return refusal("untrusted", &e),
        };
        let Ok(server) = ServerName::try_from(name.to_string()) else {
            return refusal("noHost", &format!("`{name}` is no host"));
        };
        let mut conn = match ClientConnection::new(config, server) {
            Ok(c) => c,
            Err(e) => return refusal("other", &e.to_string()),
        };
        conn.set_buffer_limit(None);
        self.next += 1;
        self.open.insert(
            self.next,
            Session {
                conn,
                plain: Vec::new(),
                back: Vec::new(),
                ended: false,
            },
        );
        reply(&[b"ok", self.next.to_string().as_bytes()])
    }

    /// The step of session `n` that answered `reply` was cancelled before the reply
    /// came: the next step answers what it held.
    pub fn undo(&mut self, reply: &[u8], n: u64) {
        let (Some(s), Some(f)) = (self.open.get_mut(&n), crate::wire::fields(reply)) else {
            return;
        };
        if let [_, _, plain, out] = f[..] {
            s.plain.splice(..0, plain.iter().copied());
            s.back.splice(..0, out.iter().copied());
        }
    }
}
