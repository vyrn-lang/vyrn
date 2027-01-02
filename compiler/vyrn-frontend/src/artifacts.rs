//! Artifacts: what a project builds, and where each one runs.
//!
//! An artifact is an entry point and a target. The target declares
//! capabilities, not a build: `wasi` and `browser` run identical wasm under
//! hosts that answer the WASI imports differently, and no `vyrn.von` edit
//! gives a browser a filesystem.
//!
//! ```json
//! { "artifacts": {
//!     "api": { "entry": "server/main.vyrn", "target": "native" },
//!     "app": { "entry": "client/boot.vyrn", "target": "browser" } } }
//! ```
//!
//! The `main` and `server` keys are sugar for native artifacts and `client`
//! for a browser one, each under its key's name. With neither the map nor a
//! sugar key, [`from_manifest`] returns `None` and nothing is checked;
//! [`crate::floor`] reads the map.

use crate::audience::RealPath;
use crate::document::Value;

/// Where an artifact runs: the capability set it gets, in the manifest's
/// vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A binary for the machine that built it.
    Native,
    /// Wasm under a WASI host: a filesystem, stdin, args.
    Wasi,
    /// The same wasm in a page: a clock and a CSPRNG, and no filesystem.
    Browser,
    /// A package of another language, whose programs call the entry's exported functions
    /// ([`crate::exports`]).
    Library,
    /// A host with no network, which no manifest can name: the floor's
    /// witness that `net` is refused where it is missing.
    #[cfg(test)]
    Offline,
}

/// The values `artifacts.<name>.target` accepts, for diagnostics; it must
/// match [`Target::parse`].
pub const TARGETS: &str = "native, wasi, browser";

impl Target {
    pub fn parse(s: &str) -> Option<Target> {
        Some(match s {
            "native" => Target::Native,
            "wasi" => Target::Wasi,
            "browser" => Target::Browser,
            _ => return None,
        })
    }
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Target::Native => "native",
            Target::Wasi => "wasi",
            Target::Browser => "browser",
            Target::Library => "library",
            #[cfg(test)]
            Target::Offline => "offline",
        })
    }
}

/// One declared artifact: its name, the entry point it is built from, and
/// where it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// The `artifacts` key, or the sugar key (`main`, `server`, `client`).
    pub name: String,
    /// The entry point as a slash path, resolved against the manifest's directory
    /// as an audience entry point is.
    pub entry: String,
    pub target: Target,
    /// For [`Target::Library`], the module that writes the package: the one that declares the
    /// record of the artifact, as an import names it.
    pub by: Option<String>,
}

/// What a project builds, with the base directory and file-identity function
/// the floor decides on. It mirrors [`crate::audience::AudienceMap`], because
/// artifact and audience entry points are the same paths.
#[derive(Debug, Clone, Default)]
pub struct ArtifactMap {
    /// The declared artifacts, sugar first, in manifest order.
    pub list: Vec<Artifact>,
    /// The libraries of other languages that a page has: those with the key `page`.
    pub page: Vec<String>,
    /// The project directory as a slash path. Empty means every path is inside.
    pub base: String,
    /// The consumer's file-identity function ([`crate::manifest::real_path`] in
    /// both real ones), or `None` when paths are compared as written.
    pub realpath: Option<RealPath>,
}

/// Two maps are equal when they declare the same thing; `realpath` is the
/// consumer's reading of the disk.
impl PartialEq for ArtifactMap {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list && self.page == other.page && self.base == other.base
    }
}

impl Eq for ArtifactMap {}

impl ArtifactMap {
    /// Decides on file identity as `f` reports it; the base and every entry are
    /// converted too, or nothing matches.
    pub fn with_realpath(mut self, f: RealPath) -> Self {
        self.base = f(&self.base).unwrap_or(self.base);
        for a in self.list.iter_mut() {
            a.entry = f(&a.entry).unwrap_or_else(|| a.entry.clone());
        }
        self.realpath = Some(f);
        self
    }

    /// Returns `path` as file identity: what the filesystem calls it, or `path`
    /// for a banner, a remote key or an in-memory module.
    fn identity(&self, path: &str) -> String {
        match self.realpath {
            Some(f) => f(path).unwrap_or_else(|| path.to_string()),
            None => path.to_string(),
        }
    }

    /// Returns the artifact whose entry is `root`. `None` means no floor: a file
    /// no artifact names gets no capability check, even under a manifest.
    pub fn artifact_for(&self, root: &str) -> Option<&Artifact> {
        let root = self.identity(root);
        self.list
            .iter()
            .find(|a| crate::audience::same_path(&a.entry, &root, &self.base))
    }

    /// Returns `path` as a project reader types it: relative to the project
    /// directory when inside it.
    pub fn display_path(&self, path: &str) -> String {
        let path = self.identity(path);
        // A banner keeps its shape and displays its importer like any path. Both
        // separators (`\u{1f}` and `" at "`) render as ` at `. Nested generation
        // nests banners, so every inner separator is replaced too, and no invisible
        // U+001F reaches a printed diagnostic.
        if let Some(at) = crate::loader::generated_importer(&path) {
            let head = &path[..path.len() - at.len()];
            let head = head
                .strip_suffix(crate::loader::GEN_SEP)
                .or_else(|| head.strip_suffix(" at "))
                .unwrap_or(head);
            let head = crate::loader::shown_key(head, None);
            return format!("{head} at {}", self.display_path(at));
        }
        crate::audience::relative_to(&path, &self.base).unwrap_or(path)
    }
}

/// Returns the artifacts a manifest declares (the `artifacts` map and the
/// sugar keys), or `None` when it declares neither.
///
/// It takes the parsed document, as [`crate::audience::from_manifest`] does.
/// Entry paths join `base`, the manifest's directory. `Err` is a contradictory
/// declaration; whether an entry file exists is not checked here.
pub fn from_manifest(doc: &Value, base: &str) -> Result<Option<ArtifactMap>, String> {
    let base = base.replace('\\', "/").trim_end_matches('/').to_string();
    let at = format!("{base}/vyrn.von");
    let entry_path = |rel: &str| -> String {
        crate::loader::normalize(&if base.is_empty() {
            rel.to_string()
        } else {
            format!("{base}/{rel}")
        })
    };

    // The sugar: `main` and `server` build for the machine that runs them;
    // `client` reaches a browser.
    let map = |list: Vec<Artifact>| ArtifactMap {
        list,
        page: Vec::new(),
        base: base.clone(),
        realpath: None,
    };
    let mut out: Vec<Artifact> = Vec::new();
    for (key, target) in [
        ("main", Target::Native),
        ("server", Target::Native),
        ("client", Target::Browser),
    ] {
        if let Some(rel) = doc.text(key) {
            out.push(Artifact {
                name: key.to_string(),
                entry: entry_path(rel),
                target,
                by: None,
            });
        }
    }

    for (name, v) in doc.get("artifacts").map_or(&[][..], Value::entries) {
        let Some(entry) = v.text("entry") else {
            return Err(format!("artifact `{name}` in {at} has no `entry`"));
        };
        // A record of another module is a package of another language, which that module writes.
        let by = match v {
            Value::Record { module, .. } if module != "std/project" => Some(module.clone()),
            _ => None,
        };
        let target = match (&by, v.text("target").unwrap_or_default()) {
            (Some(_), _) => Target::Library,
            (None, target) => Target::parse(target).ok_or_else(|| {
                format!(
                    "unknown target `{target}` for artifact `{name}` in {at} \
                     (expected one of: {TARGETS})"
                )
            })?,
        };
        let artifact = Artifact {
            name: name.clone(),
            entry: entry_path(entry),
            target,
            by,
        };
        if let Some(i) = out.iter().position(|a| a.name == artifact.name) {
            // Against a sugar key, an identical redeclaration is accepted: writing
            // artifacts out in full is how a project leaves the sugar.
            if out[i] == artifact {
                continue;
            }
            return Err(format!(
                "artifact `{name}` in {at} disagrees with the `{name}` key: \
                 `{}` ({}) against `{}` ({})",
                artifact.entry, artifact.target, out[i].entry, out[i].target
            ));
        }
        out.push(artifact);
    }
    Ok((!out.is_empty()).then(|| map(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_text(json: &str, base: &str) -> Result<Option<ArtifactMap>, String> {
        from_manifest(&Value::of_json(json), base)
    }

    fn ok(json: &str) -> Vec<Artifact> {
        from_text(json, "/p").unwrap().unwrap().list
    }

    #[test]
    fn no_artifacts_and_no_entry_keys_is_no_map() {
        assert_eq!(from_text(r#"{"name":"x"}"#, "/p").unwrap(), None);
    }

    /// Only a declared entry point has an artifact.
    #[test]
    fn only_a_declared_entry_point_has_an_artifact() {
        let m = from_text(
            r#"{"artifacts":{"app":{"entry":"client/boot.vyrn","target":"browser"}}}"#,
            "/p",
        )
        .unwrap()
        .unwrap();
        assert_eq!(m.artifact_for("/p/client/boot.vyrn").unwrap().name, "app");
        // The same file, spelled from inside the project.
        assert_eq!(m.artifact_for("client/boot.vyrn").unwrap().name, "app");
        assert!(m.artifact_for("/p/client/other.vyrn").is_none());
        assert!(m.artifact_for("/p/examples/externdemo.vyrn").is_none());
        assert_eq!(m.display_path("/p/server/db.vyrn"), "server/db.vyrn");
    }

    /// A deeper file sharing the entry's tail is not that entry point.
    #[test]
    fn a_shared_tail_does_not_resolve_to_an_artifact() {
        let m = from_text(
            r#"{"artifacts":{"app":{"entry":"main.vyrn","target":"native"}}}"#,
            "",
        )
        .unwrap()
        .unwrap();
        assert!(m.artifact_for("/p/screens/main.vyrn").is_none());
        // The genuine spelling still answers.
        assert_eq!(m.artifact_for("main.vyrn").unwrap().name, "app");
    }

    /// Every separator of nested banners displays as ` at `.
    #[test]
    fn a_nested_banners_display_path_renders_every_separator() {
        let m = from_text(
            r#"{"artifacts":{"app":{"entry":"client/boot.vyrn","target":"browser"}}}"#,
            "/p",
        )
        .unwrap()
        .unwrap();
        let sep = crate::loader::GEN_SEP;
        let nested = format!(
            "generated by i18n(\"../app/strings\"){sep}generated by \
             components(\"./widgets\"){sep}/p/client/boot.vyrn"
        );
        assert_eq!(
            m.display_path(&nested),
            "generated by i18n(\"../app/strings\") at generated by \
             components(\"./widgets\") at client/boot.vyrn"
        );
    }

    #[test]
    fn the_documented_shape() {
        let a = ok(r#"{"artifacts":{
            "api":{"entry":"server/main.vyrn","target":"native"},
            "app":{"entry":"client/boot.vyrn","target":"browser"}}}"#);
        assert_eq!(
            a,
            vec![
                Artifact {
                    name: "api".into(),
                    entry: "/p/server/main.vyrn".into(),
                    target: Target::Native,
                    by: None,
                },
                Artifact {
                    name: "app".into(),
                    entry: "/p/client/boot.vyrn".into(),
                    target: Target::Browser,
                    by: None,
                },
            ]
        );
    }

    /// The entry-point keys are artifacts under their own names: `main` and
    /// `server` native, `client` browser.
    #[test]
    fn the_entry_point_keys_are_sugar() {
        let a = ok(r#"{"server":"server.vyrn","client":"client/boot.vyrn"}"#);
        assert_eq!(
            a,
            vec![
                Artifact {
                    name: "server".into(),
                    entry: "/p/server.vyrn".into(),
                    target: Target::Native,
                    by: None,
                },
                Artifact {
                    name: "client".into(),
                    entry: "/p/client/boot.vyrn".into(),
                    target: Target::Browser,
                    by: None,
                },
            ]
        );
        assert_eq!(ok(r#"{"main":"src/main.vyrn"}"#)[0].target, Target::Native);
    }

    /// An explicit artifact may repeat a sugar key, but not contradict it.
    #[test]
    fn an_explicit_artifact_may_repeat_a_key_but_not_contradict_it() {
        let both = r#"{"server":"server.vyrn","client":"client/boot.vyrn",
            "artifacts":{"server":{"entry":"server.vyrn","target":"native"},
                         "client":{"entry":"client/boot.vyrn","target":"browser"}}}"#;
        let a = ok(both);
        assert_eq!(a.len(), 2, "the redeclaration is one artifact, not two");
        assert_eq!(a[0].name, "server");

        let e = from_text(
            r#"{"client":"client/boot.vyrn",
                "artifacts":{"client":{"entry":"client/other.vyrn","target":"browser"}}}"#,
            "/p",
        )
        .unwrap_err();
        assert!(e.contains("disagrees with the `client` key"), "{e}");
        assert!(e.contains("client/other.vyrn"), "{e}");
        assert!(e.contains("client/boot.vyrn"), "{e}");

        // Same entry, different target is the same contradiction.
        let e = from_text(
            r#"{"client":"boot.vyrn",
                "artifacts":{"client":{"entry":"boot.vyrn","target":"native"}}}"#,
            "/p",
        )
        .unwrap_err();
        assert!(e.contains("disagrees"), "{e}");
    }

    /// The record's own module writes the package, so nothing else names it.
    #[test]
    fn a_record_of_another_module_is_a_package() {
        let of = |module: &str, fields: &[(&str, &str)]| {
            let text = |(k, v): &(&str, &str)| (k.to_string(), Value::Text(v.to_string()));
            let record = Value::Record {
                ty: "Made".to_string(),
                module: module.to_string(),
                fields: fields.iter().map(text).collect(),
            };
            let all = Value::Map(vec![("a".to_string(), record)]);
            from_manifest(&Value::Map(vec![("artifacts".to_string(), all)]), "/p")
        };
        let made = of("./zig", &[("entry", "x.vyrn")]).unwrap().unwrap().list;
        assert_eq!(made[0].target, Target::Library);
        assert_eq!(made[0].by.as_deref(), Some("./zig"));
        let program = of("std/project", &[("entry", "x.vyrn"), ("target", "wasi")]);
        let program = program.unwrap().unwrap().list;
        assert_eq!((program[0].target, &program[0].by), (Target::Wasi, &None));
        let e = of("./zig", &[]).unwrap_err();
        assert!(e.contains("`a` in /p/vyrn.von has no `entry`"), "{e}");
    }

    #[test]
    fn an_unknown_target_names_the_three_valid_ones() {
        let e = from_text(
            r#"{"artifacts":{"app":{"entry":"x.vyrn","target":"wasm"}}}"#,
            "/p",
        )
        .unwrap_err();
        assert!(e.contains("unknown target `wasm`"), "{e}");
        assert!(e.contains("artifact `app`"), "{e}");
        assert!(e.contains("/p/vyrn.von"), "{e}");
        assert!(e.contains("native, wasi, browser"), "{e}");
    }

    /// A missing entry file is not refused here, so a manifest may name a file not
    /// written yet.
    #[test]
    fn a_missing_entry_file_is_not_the_manifests_business() {
        let a = ok(r#"{"artifacts":{"app":{"entry":"nope/never.vyrn","target":"wasi"}}}"#);
        assert_eq!(a[0].entry, "/p/nope/never.vyrn");
        assert_eq!(a[0].target, Target::Wasi);
    }
}
