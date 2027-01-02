//! Which modules of a project link a given one, read from their imports alone,
//! so a search across a project analyzes only files that can name a
//! declaration.

use crate::hash::{QuickMap, QuickSet};

use crate::ast::ImportSource;
use crate::loader::{normalize, resolve_spec, LoadOptions, ModuleResolver};
use crate::symbolmap::same_file;

/// The imports of the modules asked about, each read once.
pub struct Links<'a> {
    opts: &'a LoadOptions,
    files: &'a dyn ModuleResolver,
    /// A module's imports by its key; `None` for one that a generator writes.
    known: QuickMap<String, Vec<Option<String>>>,
}

impl<'a> Links<'a> {
    pub fn new(opts: &'a LoadOptions, files: &'a dyn ModuleResolver) -> Links<'a> {
        Links {
            opts,
            files,
            known: QuickMap::default(),
        }
    }

    /// Whether the module `from` may link `to`: itself, through any chain of
    /// imports, or as part of std, which a program links with no import. A
    /// generator may import any module, so an import it writes links `to`.
    pub fn may_link(&mut self, from: &str, to: &str) -> bool {
        let std = self.opts.std_root.as_deref().map(normalize);
        if std.is_some_and(|s| normalize(to).starts_with(&format!("{s}/"))) {
            return true;
        }
        let mut seen = QuickSet::default();
        let mut next = vec![normalize(from)];
        while let Some(module) = next.pop() {
            if same_file(&module, to) {
                return true;
            }
            if !seen.insert(module.clone()) {
                continue;
            }
            for import in self.imports(&module) {
                match import {
                    Some(m) => next.push(m.clone()),
                    None => return true,
                }
            }
        }
        false
    }

    /// Reads `module` as `code`, not as the text its file holds.
    pub fn read_as(&mut self, module: &str, code: &str) {
        let imports = self.imports_of(module, code);
        self.known.insert(normalize(module), imports);
    }

    fn imports(&mut self, module: &str) -> &[Option<String>] {
        if !self.known.contains_key(module) {
            let text = self.files.read(module).unwrap_or_default();
            let imports = self.imports_of(module, &text);
            self.known.insert(module.to_string(), imports);
        }
        &self.known[module]
    }

    fn imports_of(&self, module: &str, code: &str) -> Vec<Option<String>> {
        let Ok(tokens) = crate::lexer::lex(code) else {
            return Vec::new();
        };
        let (program, _) = crate::parser::parse_accum(tokens);
        (program.imports.iter())
            .filter_map(|i| match &i.source {
                ImportSource::Path(spec) => resolve_spec(spec, module, self.opts).ok().map(Some),
                ImportSource::Generator { .. } => Some(None),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::MapResolver;

    #[test]
    fn a_module_links_what_its_imports_reach_and_what_a_generator_may() {
        let files = [
            ("a.vyrn", "import { b } from \"./b\"\n"),
            (
                "b.vyrn",
                "import { c } from \"./c\"\nimport { a } from \"./a\"\n",
            ),
            ("c.vyrn", ""),
            ("d.vyrn", ""),
            ("g.vyrn", "import * as api from client(\"./server\")\n"),
        ];
        let files = files.map(|(p, t)| (p.to_string(), t.to_string()));
        let (opts, files) = (
            LoadOptions::default(),
            MapResolver(files.into_iter().collect()),
        );
        let mut links = Links::new(&opts, &files);
        assert!(links.may_link("a.vyrn", "c.vyrn"));
        assert!(links.may_link("c.vyrn", "c.vyrn"));
        assert!(!links.may_link("a.vyrn", "d.vyrn"), "a cycle ends");
        assert!(!links.may_link("c.vyrn", "a.vyrn"));
        assert!(links.may_link("g.vyrn", "d.vyrn"));
    }
}
