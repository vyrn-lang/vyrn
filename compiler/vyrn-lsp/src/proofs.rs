//! What a build proves of each open document, found on a thread of its own.
//!
//! An analysis says which checks the compiler sees no need for. A build leaves one out only
//! where the logic kernel has the proof, and a search for one may take seconds. So the server
//! asks for the proofs of a document when it is opened or saved, goes on answering, and tells the
//! client once they are there ([`FOUND`]).

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use lsp_server::{Message, Notification};
use lsp_types::Url;
use vyrn_frontend::session::Session;
use vyrn_frontend::symbols::FnNote;
use vyrn_frontend::{Analysis, FnCost};

/// The notification that says the lenses and hints of a document changed without an edit.
pub const FOUND: &str = "vyrn/proofsFound";

/// A document to prove, and every open buffer.
struct Asked {
    uri: Url,
    text: String,
    overlays: HashMap<String, String>,
}

/// What a build of `text` proves.
pub struct Proved {
    text: String,
    /// The costs, with each check a build keeps.
    cost: Vec<FnCost>,
    /// A note per function whose proofs the kernel gave up.
    pub notes: Vec<FnNote>,
}

/// Sends the client a message; `None` once the server ends, so that a proof under way holds
/// nothing the end waits for.
type Tell = Arc<Mutex<Option<Box<dyn Fn(Message) + Send>>>>;

/// The thread that proves, and what it found last of each document.
pub struct Proofs {
    asks: Sender<Asked>,
    answers: Receiver<(Url, Proved)>,
    found: HashMap<Url, Proved>,
    tell: Tell,
}

impl Drop for Proofs {
    fn drop(&mut self) {
        (self.tell.lock().unwrap_or_else(PoisonError::into_inner)).take();
    }
}

impl Proofs {
    /// Starts the thread. It sends the client [`FOUND`] through `tell` for each answer.
    pub fn start(tell: impl Fn(Message) + Send + 'static) -> Proofs {
        let tell: Tell = Arc::new(Mutex::new(Some(Box::new(tell))));
        let client = tell.clone();
        let (asks, asked) = channel::<Asked>();
        let (answer, answers) = channel();
        let work = move || {
            // Its own session: the editor's keeps judgments, and a build reads every body.
            let session = Session::new(false);
            let mut waiting: Vec<Asked> = Vec::new();
            loop {
                if waiting.is_empty() {
                    let Ok(next) = asked.recv() else { return };
                    waiting.push(next);
                }
                // The newest text of a document is the one to prove.
                for next in asked.try_iter() {
                    waiting.retain(|a| a.uri != next.uri);
                    waiting.push(next);
                }
                let Asked {
                    uri,
                    text,
                    overlays,
                } = waiting.remove(0);
                let prove = || crate::proved_by(&session, &uri, &text, &overlays);
                // A panic costs one answer, not the editor.
                let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(prove));
                let Ok(Some((cost, notes))) = found else {
                    continue;
                };
                let told = Notification::new(FOUND.into(), serde_json::json!({ "uri": uri }));
                if answer.send((uri, Proved { text, cost, notes })).is_err() {
                    return;
                }
                let client = client.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(tell) = &*client {
                    tell(Message::Notification(told));
                }
            }
        };
        let thread = std::thread::Builder::new().name("vyrn-lsp proofs".into());
        // As deep as the thread that analyses.
        _ = thread.stack_size(64 * 1024 * 1024).spawn(work);
        Proofs {
            asks,
            answers,
            found: HashMap::new(),
            tell,
        }
    }

    pub fn ask(&self, uri: Url, text: String, overlays: HashMap<String, String>) {
        _ = self.asks.send(Asked {
            uri,
            text,
            overlays,
        });
    }

    /// The documents with a new answer since the last call.
    pub fn arrived(&mut self) -> Vec<Url> {
        let new: Vec<(Url, Proved)> = self.answers.try_iter().collect();
        new.into_iter()
            .map(|(uri, proved)| {
                self.found.insert(uri.clone(), proved);
                uri
            })
            .collect()
    }

    /// Gives `analysis` of `text` the costs a build has, where that text was proved.
    pub fn apply(&self, uri: &Url, text: &str, analysis: &mut Analysis) {
        if let Some(p) = self.found.get(uri).filter(|p| p.text == text) {
            analysis.cost = p.cost.clone();
        }
    }

    /// The notes of `uri`, which may be of an earlier text of it.
    pub fn notes(&self, uri: &Url) -> &[FnNote] {
        self.found.get(uri).map_or(&[], |p| &p.notes)
    }

    pub fn forget(&mut self, uri: &Url) {
        self.found.remove(uri);
    }
}
