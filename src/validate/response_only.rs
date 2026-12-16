//! The places of a document that only responses use: a response body or header, or a component that only those refer
//! to, through any chain of `$ref`s. A response comes from the API: the client author cannot change what it declares.

use std::collections::{BTreeMap, BTreeSet};

use crate::json::{Doc, each_object};
use crate::walk::{self, Obj, Visit};

/// Who uses a place: a response, anything else, or both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Uses {
    response: bool,
    other: bool,
}

impl Uses {
    fn add(&mut self, more: Self) -> bool {
        let before = *self;
        self.response |= more.response;
        self.other |= more.other;
        *self != before
    }
}

/// The Response Objects of a document and who uses each target of a `$ref`.
pub(super) struct ResponseOnly {
    responses: BTreeSet<String>,
    targets: BTreeMap<String, Uses>,
}

impl ResponseOnly {
    pub(super) fn new(doc: &Doc) -> Self {
        struct Responses(BTreeSet<String>);
        impl Visit for Responses {
            fn response(&mut self, _: &mut Obj, ptr: &str) {
                self.0.insert(ptr.to_owned());
            }
        }
        let mut responses = Responses(BTreeSet::new());
        walk::walk(&mut doc.root.clone(), &mut responses);
        let mut refs = vec![];
        each_object(&doc.root, "", "", &mut |o, ptr| {
            if let Some(target) = doc.ref_pointer(o) {
                refs.push((ptr.to_owned(), target));
            }
        });
        let targets = refs.iter().map(|(_, t)| (t.clone(), Uses::default())).collect();
        let mut places = Self { responses: responses.0, targets };
        loop {
            let mut changed = false;
            for (at, target) in &refs {
                let uses = places.uses(at);
                changed |= places.targets.get_mut(target).is_some_and(|u| u.add(uses));
            }
            if !changed {
                return places;
            }
        }
    }

    /// Do only responses use the place at `ptr`?
    pub(super) fn only(&self, ptr: &str) -> bool {
        self.uses(ptr) == Uses { response: true, other: false }
    }

    /// Who uses the place at `ptr`: those of each `$ref` target around it, and the response around it. A place in no
    /// response counts as used by anything else, unless it is a component that a `$ref` reaches.
    fn uses(&self, ptr: &str) -> Uses {
        let around = std::iter::once(ptr).chain(ptr.match_indices('/').map(|(i, _)| &ptr[..i]));
        let mut uses = Uses::default();
        let mut referred = false;
        for place in around {
            if self.responses.contains(place) {
                uses.response = true;
            }
            if let Some(u) = self.targets.get(place) {
                referred = true;
                uses.add(*u);
            }
        }
        if !uses.response && !(referred && ptr.starts_with("/components/")) {
            uses.other = true;
        }
        uses
    }
}
