//! The Debug Adapter Protocol's messages: a `Content-Length` header, then JSON.

use std::io::{BufRead, Read, Write};
use std::sync::Mutex;
use vyrn_frontend::schema::{parse_json, Json};

/// One request of the editor's.
pub struct Request {
    seq: f64,
    pub command: String,
    pub args: Json,
}

impl Request {
    pub fn text(&self, key: &str) -> Option<String> {
        self.args.get(key)?.as_str().map(str::to_string)
    }

    pub fn number(&self, key: &str) -> Option<i64> {
        super::number(self.args.get(key))
    }

    pub fn items(&self, key: &str) -> &[Json] {
        match self.args.get(key) {
            Some(Json::Arr(items)) => items,
            _ => &[],
        }
    }
}

/// The next request, `None` once the input ends or is no message.
pub fn read(from: &mut impl BufRead) -> Option<Request> {
    loop {
        let mut length = None;
        loop {
            let mut line = String::new();
            if from.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<u64>().ok();
            }
        }
        let mut body = Vec::new();
        from.take(length?).read_to_end(&mut body).ok()?;
        let message = parse_json(std::str::from_utf8(&body).ok()?).ok()?;
        // An editor also answers what an adapter asks it, and this one asks nothing.
        if message.get("type").and_then(Json::as_str) != Some("request") {
            continue;
        }
        return Some(Request {
            seq: match message.get("seq") {
                Some(Json::Num(n)) => *n,
                _ => 0.0,
            },
            command: message.get("command")?.as_str()?.to_string(),
            args: message.get("arguments").cloned().unwrap_or(Json::Null),
        });
    }
}

/// Standard output, one message at a time, each with the next number.
#[derive(Default)]
pub struct Wire(Mutex<u64>);

impl Wire {
    fn send(&self, kind: &str, fields: Vec<(&'static str, Json)>) {
        let mut seq = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *seq += 1;
        let mut all = vec![("seq", num(*seq as f64)), ("type", text(kind))];
        all.extend(fields);
        let body = obj(all).to_string();
        let mut out = std::io::stdout().lock();
        // An editor that is gone ends the session where its requests are read.
        let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
        let _ = out.flush();
    }

    fn respond(&self, r: &Request, ok: bool, rest: (&'static str, Json)) {
        self.send(
            "response",
            vec![
                ("request_seq", num(r.seq)),
                ("command", text(&r.command)),
                ("success", Json::Bool(ok)),
                rest,
            ],
        );
    }

    pub fn reply(&self, r: &Request, body: Json) {
        self.respond(r, true, ("body", body));
    }

    pub fn refuse(&self, r: &Request, why: &str) {
        self.respond(r, false, ("message", text(why)));
    }

    pub fn event(&self, name: &str, body: Json) {
        self.send("event", vec![("event", text(name)), ("body", body)]);
    }

    pub fn output(&self, category: &str, said: &str) {
        if !said.is_empty() {
            let body = [("category", text(category)), ("output", text(said))];
            self.event("output", obj(body));
        }
    }
}

pub fn obj(fields: impl IntoIterator<Item = (&'static str, Json)>) -> Json {
    Json::Obj(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

pub fn list(items: impl IntoIterator<Item = Json>) -> Json {
    Json::Arr(items.into_iter().collect())
}

pub fn text(s: &str) -> Json {
    Json::Str(s.to_string())
}

pub fn num(n: f64) -> Json {
    Json::Num(n)
}
