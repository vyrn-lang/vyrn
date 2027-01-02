//! Remote imports (`github:`, `gist:`, `https:`): resolving floating refs,
//! fetching with `curl`, and pinning in `vyrn.lock`. Reading the pin and the
//! cache lives in [`vyrn_frontend::manifest`], because the LSP must reach the
//! same verdict without the network. The sha256 is verified on every load.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};

// The lock and cache readers live in `vyrn_frontend::manifest`: the LSP reads
// them too, and a second reader of a pin is a second answer.
pub use vyrn_frontend::hash::sha256_hex;
use vyrn_frontend::loader::DiskResolver;
pub use vyrn_frontend::manifest::{cache_dir, pinned_blob, vendor_dir, write_blob, Folder, Lock};

/// `rest`, a specifier after `github:`, as the repository and each ref it may name with the path
/// after it.
fn github(rest: &str) -> Result<(&str, Vec<(&str, &str)>), String> {
    // github:owner/repo@ref/path(.vyrn)
    let (repo, rest) = rest
        .split_once('@')
        .ok_or("github specifier needs `@ref`")?;
    // The ref and the path share `/`: `feature/2/api/src/x.vyrn` may name
    // ref `feature` or `feature/2`. `@ref=<ref>/<path>` names the split;
    // without it every `/` boundary is a candidate ref, shortest first.
    let refs = match rest.strip_prefix("ref=") {
        Some(explicit) => vec![explicit.split_once('/').unwrap_or((explicit, ""))],
        None => (rest.match_indices('/'))
            .map(|(i, _)| (&rest[..i], &rest[i + 1..]))
            .chain([(rest, "")])
            .collect(),
    };
    Ok((repo, refs))
}

/// The commit one of `refs` names in the repository `repo` of GitHub, and the path after it.
fn resolved<'a>(
    repo: &str,
    refs: &[(&'a str, &'a str)],
    spec: &str,
) -> Result<(String, &'a str), String> {
    // Already a commit: immutable, no network.
    if let Some((r, path)) = refs.first().filter(|(r, _)| is_commit(r)) {
        return Ok((r.to_string(), path));
    }
    let url = format!("https://github.com/{repo}");
    ls_remote_ref(&url, refs, spec, ls_remote_once)
}

fn is_commit(r: &str) -> bool {
    r.len() == 40 && r.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Turns a remote specifier into an immutable URL. A floating github ref is
/// pinned to a commit via `git ls-remote`, which uses the network.
pub fn resolve_to_url(spec: &str) -> Result<String, String> {
    if let Some(rest) = spec.strip_prefix("github:") {
        let (repo, mut refs) = github(rest)?;
        refs.retain(|(_, path)| !path.is_empty());
        if refs.is_empty() {
            return Err(match rest.contains("@ref=") {
                true => "`@ref=<ref>/<path>` needs the file path after the ref",
                false => "github specifier needs a file path",
            }
            .to_string());
        }
        let (sha, path) = resolved(repo, &refs, spec)?;
        return Ok(format!(
            "https://raw.githubusercontent.com/{repo}/{sha}/{path}"
        ));
    }
    if let Some(rest) = spec.strip_prefix("gist:") {
        // gist:user/id[@rev]/file(.vyrn)
        let mut segs = rest.splitn(3, '/');
        let user = segs.next().ok_or("gist specifier needs user/id/file")?;
        let id_rev = segs.next().ok_or("gist specifier needs user/id/file")?;
        let file = segs.next().ok_or("gist specifier needs a file name")?;
        let (id, rev) = match id_rev.split_once('@') {
            Some((i, r)) => (i, Some(r)),
            None => (id_rev, None),
        };
        return Ok(match rev {
            Some(r) => format!("https://gist.githubusercontent.com/{user}/{id}/raw/{r}/{file}"),
            None => format!("https://gist.githubusercontent.com/{user}/{id}/raw/{file}"),
        });
    }
    if spec.starts_with("https://") {
        return Ok(spec.to_string());
    }
    Err(format!("not a remote specifier: {spec}"))
}

/// Resolves a floating github ref to a commit by probing each candidate.
/// Exactly one live ref wins; several refuse as ambiguous, because a guess
/// pins an arbitrary branch; none reports the shortest reading's failure.
/// `probe` is the network edge, so the choice is testable offline.
fn ls_remote_ref<'a>(
    url: &str,
    candidates: &[(&'a str, &'a str)],
    spec: &str,
    mut probe: impl FnMut(&str, &str) -> Result<String, String>,
) -> Result<(String, &'a str), String> {
    let mut live: Vec<(&str, (String, &str))> = Vec::new();
    let mut first_err = String::new();
    for (r, path) in candidates {
        match probe(url, r) {
            Ok(sha) => live.push((r, (sha, path))),
            Err(e) => {
                if first_err.is_empty() {
                    first_err = e;
                }
            }
        }
    }
    match live.len() {
        1 => Ok(live.remove(0).1),
        0 => Err(first_err),
        _ => Err(format!(
            "`{spec}` is ambiguous: refs {} all exist in {url} \u{2014} \
             write `@ref=<ref>/<path>` to name the ref and the file path explicitly",
            live.iter()
                .map(|(r, _)| format!("`{r}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn ls_remote_once(url: &str, r: &str) -> Result<String, String> {
    let out = Command::new("git")
        .args(["ls-remote", url, r])
        .output()
        .map_err(|e| format!("cannot run git ls-remote: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace()
        .next()
        .filter(|s| s.len() == 40)
        .map(str::to_string)
        .ok_or_else(|| format!("cannot resolve ref `{r}` in {url}"))
}

/// The refusal for fetched bytes that differ from the pinned bytes, shared by
/// [`RemoteResolver`] and `vyrn update --locked`. `remedy` is the command that
/// accepts the new content.
pub fn upstream_changed(spec: &str, url: &str, got: &str, pinned: &str, remedy: &str) -> String {
    format!(
        "`{spec}` fetched from {url} hashes {got}, but vyrn.lock pins {pinned} \u{2014} \
         the upstream changed under an immutable URL; refusing to build \
         (run `{remedy}` to accept the new content deliberately)"
    )
}

/// Fetches a URL's bytes with `curl -sL --fail`, trying again where the answer
/// is transient: a timeout, 408, 429 or a 5xx.
///
/// A lock file is data, so a crafted entry like `-K/etc/passwd` must never
/// become a curl option. Only `https://` and local `file://` URLs are fetched;
/// the sha256 gate still decides what the build accepts, and `--` ends curl's
/// option parsing.
pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") && !url.starts_with("file://") {
        return Err(format!("refusing to fetch a non-https URL: {url}"));
    }
    let out = Command::new("curl")
        .args(["-sL", "--fail", "--retry", "4", "--", url])
        .output()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "fetch failed for {url} (curl exit {:?})",
            out.status.code()
        ));
    }
    Ok(out.stdout)
}

/// Brings the files of the package `spec` ([`manifest::Package`]) to this machine: what `lock`
/// pins, else what its ref names now, which is then pinned.
///
/// The archive is a blob as a module's text is, so the cache, `vyrn vendor` and the hash of the
/// lock hold for it too.
pub fn fetch_package(spec: &str, lock: &mut Lock, offline: bool) -> Result<(), String> {
    let pin = lock.entries.get(spec).cloned();
    if offline {
        return Err(format!(
            "the library `{spec}` is not {}, and this is an offline build",
            if pin.is_some() {
                "cached"
            } else {
                "in vyrn.lock"
            }
        ));
    }
    let folder = match &pin {
        Some((url, _)) => Folder::of_url(url),
        None => {
            let rest = spec.strip_prefix("github:").unwrap_or(spec);
            let (repo, refs) = github(rest)?;
            let (commit, dir) = resolved(repo, &refs, spec)?;
            let dir = dir.trim_end_matches('/');
            Folder::of_url(
                &format!("https://github.com/{repo}/tree/{commit}/{dir}").trim_end_matches('/'),
            )
        }
    };
    let folder = folder.ok_or_else(|| format!("`{spec}` names no directory of a repository"))?;
    let bytes = archive(&folder)?;
    let got = sha256_hex(&bytes);
    match pin {
        Some((url, sha)) if got != sha => {
            return Err(upstream_changed(spec, &url, &got, &sha, "vyrn update"))
        }
        Some(_) => {}
        None => {
            lock.entries
                .insert(spec.to_string(), (folder.url(), got.clone()));
            lock.dirty = true;
        }
    }
    write_blob(&cache_dir(), &got, &bytes)
}

/// The files of `folder` as the tar that git writes of them, the same bytes on every host.
fn archive(folder: &Folder) -> Result<Vec<u8>, String> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let at = std::env::temp_dir().join(format!("vyrn-package-{}-{n}", std::process::id()));
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("--literal-pathspecs")
            .args(args)
            // A repository that wants a password is an error, not a question.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_DIR", &at)
            .output()
            .map_err(|e| format!("cannot run git: {e}"))?;
        match out.status.success() {
            true => Ok(out.stdout),
            false => Err(format!(
                "cannot fetch {}: {}",
                folder.url(),
                String::from_utf8_lossy(&out.stderr).trim()
            )),
        }
    };
    let bytes = (|| {
        git(&["init", "-q", "--bare"])?;
        git(&["fetch", "-q", "--depth", "1", &folder.repo, &folder.commit])?;
        // No setting of this machine changes a line ending or a file's mode.
        let mut args = vec!["-c", "core.autocrlf=false", "-c", "core.eol=lf"];
        args.extend(["-c", "tar.umask=0022", "archive", "--format=tar"]);
        args.push(&folder.commit);
        if !folder.dir.is_empty() {
            args.extend(["--", &folder.dir]);
        }
        git(&args)
    })();
    let _ = std::fs::remove_dir_all(&at);
    bytes
}

/// The CLI's module resolver: local paths from disk; remote keys through
/// lock -> vendor -> cache -> network (unless offline). A new resolution marks
/// the lock dirty; the caller saves it after a successful load.
pub struct RemoteResolver {
    pub lock: Mutex<Lock>,
    /// The vendor location; `None` means no manifest.
    pub project_dir: Option<String>,
    pub offline: bool,
    /// Each local path read or listed, stamped before its first read, so a
    /// later stamp that differs is an edit the build did not see. `None`
    /// records nothing; `vyrn dev` arms it and watches what it records.
    pub seen: Option<Mutex<Stamps>>,
    /// The values the build gives, in the text of each module that declares the setting.
    pub settings: vyrn_frontend::settings::Settings,
}

/// A file's or a directory's modification time and length; `None` when it is
/// absent or unreadable.
pub type Stamp = Option<(std::time::SystemTime, u64)>;

/// Paths and their stamps, in path order.
pub type Stamps = BTreeMap<String, Stamp>;

/// The stamp of `path` now.
pub fn stamp(path: &str) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// What `m` holds. A thread that stopped while it held it left whole entries.
pub fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl RemoteResolver {
    /// Records `path` in [`RemoteResolver::seen`], if armed.
    fn note(&self, path: &str) {
        if let Some(seen) = &self.seen {
            (held(seen).entry(path.to_string())).or_insert_with(|| stamp(path));
        }
    }
}

impl RemoteResolver {
    fn read_remote(&self, spec: &str) -> Result<String, String> {
        // 1. Locked: content by hash, wherever it lives.
        let locked = held(&self.lock).entries.get(spec).cloned();
        if let Some((url, sha)) = locked {
            if let Some(r) = pinned_blob(self.project_dir.as_deref(), &sha) {
                return r;
            }
            if self.offline {
                return Err(format!(
                    "`{spec}` is locked (sha256 {sha}) but not cached, and this is an \
                     offline build \u{2014} run once online, `vyrn vendor`, or drop any copy \
                     of the file with that hash into the cache"
                ));
            }
            let bytes = fetch(&url)?;
            let got = sha256_hex(&bytes);
            if got != sha {
                return Err(upstream_changed(spec, &url, &got, &sha, "vyrn update"));
            }
            write_blob(&cache_dir(), &sha, &bytes)?;
            return String::from_utf8(bytes).map_err(|_| "module is not UTF-8".into());
        }
        // 2. Unlocked: first resolution (network), then pin.
        if self.offline {
            return Err(format!(
                "`{spec}` is not in vyrn.lock and this is an offline build"
            ));
        }
        let url = resolve_to_url(spec)?;
        let bytes = fetch(&url)?;
        let sha = sha256_hex(&bytes);
        write_blob(&cache_dir(), &sha, &bytes)?;
        if let Some(dir) = &self.project_dir {
            // Auto-vendor keeps committed repos self-contained when enabled.
            if vendor_dir(dir).parent().is_some_and(|p| p.exists()) {
                let _ = write_blob(&vendor_dir(dir), &sha, &bytes);
            }
        }
        let mut lock = held(&self.lock);
        lock.entries.insert(spec.to_string(), (url, sha));
        lock.dirty = true;
        String::from_utf8(bytes).map_err(|_| "module is not UTF-8".into())
    }
}

/// [`DiskResolver`] with `read` overridden for remote keys.
impl vyrn_frontend::loader::ModuleResolver for RemoteResolver {
    fn read(&self, resolved: &str) -> Result<String, String> {
        let text = if vyrn_frontend::loader::is_remote(resolved) {
            self.read_remote(resolved)
        } else {
            self.note(resolved);
            DiskResolver.read(resolved)
        }?;
        Ok(self.settings.apply(resolved, text))
    }
    fn read_bytes(&self, resolved: &str) -> Result<Vec<u8>, String> {
        if self.settings.change(resolved) {
            return self.read(resolved).map(String::into_bytes);
        }
        if vyrn_frontend::loader::is_remote(resolved) {
            self.read_remote(resolved).map(String::into_bytes)
        } else {
            self.note(resolved);
            DiskResolver.read_bytes(resolved)
        }
    }
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        // A remote key has no directory to enumerate. A directory's time
        // moves when an entry is created, removed or renamed.
        self.note(resolved);
        DiskResolver.list_kinds(resolved)
    }
    fn real(&self, resolved: &str) -> Option<String> {
        DiskResolver.real(resolved)
    }
    fn stamp(&self, resolved: &str) -> Option<vyrn_frontend::manifest::Stamp> {
        if vyrn_frontend::loader::is_remote(resolved) {
            return None;
        }
        self.note(resolved);
        // The cache would take the stamp of the file for the text it serves.
        (!self.settings.change(resolved)).then(|| DiskResolver.stamp(resolved))?
    }
    fn shared(&self) -> Option<&(dyn vyrn_frontend::loader::ModuleResolver + Sync)> {
        Some(self)
    }
    fn gen_cache_get(&self, key: &str) -> Option<String> {
        DiskResolver.gen_cache_get(key)
    }
    fn gen_cache_put(&self, key: &str, value: &str) {
        DiskResolver.gen_cache_put(key, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_to_url_shapes() {
        // A 40-hex ref needs no network.
        let sha = "a".repeat(40);
        assert_eq!(
            resolve_to_url(&format!("github:o/r@{sha}/src/x.vyrn")).unwrap(),
            format!("https://raw.githubusercontent.com/o/r/{sha}/src/x.vyrn")
        );
        assert_eq!(
            resolve_to_url("gist:u/abc123/f.vyrn").unwrap(),
            "https://gist.githubusercontent.com/u/abc123/raw/f.vyrn"
        );
        assert_eq!(
            resolve_to_url("gist:u/abc123@rev9/f.vyrn").unwrap(),
            "https://gist.githubusercontent.com/u/abc123/raw/rev9/f.vyrn"
        );
        assert_eq!(
            resolve_to_url("https://x.dev/m.vyrn").unwrap(),
            "https://x.dev/m.vyrn"
        );
    }

    #[test]
    fn explicit_ref_form_names_both_sides() {
        let sha = "b".repeat(40);
        assert_eq!(
            resolve_to_url(&format!("github:o/r@ref={sha}/src/x.vyrn")).unwrap(),
            format!("https://raw.githubusercontent.com/o/r/{sha}/src/x.vyrn")
        );
        let e = resolve_to_url("github:o/r@ref=main").unwrap_err();
        assert!(e.contains("needs the file path"), "{e}");
    }

    #[test]
    fn slashed_refs_disambiguate_shortest_first_or_refuse() {
        let url = "https://github.com/o/r";
        // One live ref wins, whatever its length.
        let sha = ls_remote_ref(
            url,
            &[("feature", "2/x.vyrn"), ("feature/2", "x.vyrn")],
            "github:o/r@feature/2/x.vyrn",
            |_, r| match r {
                "feature/2" => Ok("b".repeat(40)),
                _ => Err(format!("cannot resolve ref `{r}`")),
            },
        )
        .unwrap();
        assert_eq!(sha, ("b".repeat(40), "x.vyrn"));
        // Two live refs refuse, naming both and the way out.
        let e = ls_remote_ref(
            url,
            &[("feature", "2/x.vyrn"), ("feature/2", "x.vyrn")],
            "github:o/r@feature/2/x.vyrn",
            |_, _| Ok("c".repeat(40)),
        )
        .unwrap_err();
        assert!(e.contains("`feature`"), "{e}");
        assert!(e.contains("`feature/2`"), "{e}");
        assert!(e.contains("@ref="), "{e}");
        // None lives: the shortest reading's failure is what is reported.
        let e = ls_remote_ref(url, &[("main", "dev"), ("main/dev", "")], "spec", |_, r| {
            Err(format!("cannot resolve ref `{r}`"))
        })
        .unwrap_err();
        assert!(e.contains("cannot resolve ref `main`"), "{e}");
    }

    #[test]
    fn fetch_refuses_non_https_and_option_looking_urls() {
        // A crafted URL never becomes a curl option, and plaintext is never
        // fetched.
        for url in [
            "http://x.dev/m.vyrn",
            "-K/etc/passwd",
            "--output=/tmp/evil",
            "ftp://x.dev/m.vyrn",
        ] {
            let e = fetch(url).unwrap_err();
            assert!(e.contains("refusing to fetch"), "{url}: {e}");
        }
    }

    /// The blob sits in a vendor directory of the test's own: the user cache is
    /// shared with every other run on the machine, and the tamper would reach them.
    #[test]
    fn locked_content_loads_offline_from_a_copy_and_rejects_tampering() {
        let text = b"export fn one() -> Int64 { return 1 }\n";
        let sha = sha256_hex(text);
        let dir = std::env::temp_dir().join(format!("vyrn-remote-test-{}", std::process::id()));
        let project = dir.to_string_lossy().into_owned();
        write_blob(&vendor_dir(&project), &sha, text).unwrap();
        let mut lock = Lock::load(dir.join("vyrn.lock")).unwrap();
        lock.entries.insert(
            "https://x.dev/one.vyrn".into(),
            ("https://x.dev/one.vyrn".into(), sha.clone()),
        );
        let r = RemoteResolver {
            lock: Mutex::new(lock),
            project_dir: Some(project.clone()),
            offline: true,
            seen: None,
            settings: Default::default(),
        };
        let got = r.read_remote("https://x.dev/one.vyrn").unwrap();
        assert_eq!(got.as_bytes(), text);

        // Tamper with the copy: the hash check must fail loudly.
        std::fs::write(vendor_dir(&project).join(&sha), b"evil").unwrap();
        let e = r.read_remote("https://x.dev/one.vyrn").unwrap_err();
        assert!(e.contains("does not match its recorded sha256"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_without_lock_is_a_clear_error() {
        let dir = std::env::temp_dir().join(format!("vyrn-remote-test2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = Lock::load(dir.join("vyrn.lock")).unwrap();
        let r = RemoteResolver {
            lock: Mutex::new(lock),
            project_dir: None,
            offline: true,
            seen: None,
            settings: Default::default(),
        };
        let e = r.read_remote("https://x.dev/never-seen.vyrn").unwrap_err();
        assert!(e.contains("not in vyrn.lock"), "{e}");
    }
}
