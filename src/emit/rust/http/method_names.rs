//! The names of operations next to the methods and functions that a client and a server declare themselves.

use std::collections::BTreeSet;

use super::shared::is_path;
use super::{client, server};
use crate::emit::Options;
use crate::emit::rust::names::{RESERVED, snake};
use crate::ir::Api;
use crate::ir::http::OpKind;
use crate::ir::names::{reserved, unique};

/// Returns the methods and functions that the module of `api` declares beside those of its operations: of the path
/// operations, and then of the webhooks and callbacks.
pub(crate) fn own_names(api: &Api, opts: &Options) -> [BTreeSet<String>; 2] {
    [false, true].map(|hooks| {
        let client = opts.client.iter().flat_map(|_| client::own_methods(api, hooks));
        client.chain(opts.server.iter().flat_map(|_| server::own_functions(api, hooks))).collect()
    })
}

/// Numbers each operation of `api` that has one of the names that [`own_names`] returned.
pub(crate) fn number_operations(api: &mut Api, [paths, hooks]: &[BTreeSet<String>; 2]) {
    let mut taken: BTreeSet<String> = api.http.operations.iter().map(|op| op.name.key()).collect();
    let own = paths.iter().chain(hooks).map(String::as_str);
    taken.extend(reserved(&RESERVED.operations.iter().copied().chain(own).collect::<Vec<_>>()));
    let mut renamed = vec![];
    for op in &mut api.http.operations {
        let own = if is_path(op) { paths } else { hooks };
        if own.contains(&snake(&op.name)) {
            let name = unique(op.name.clone(), &mut taken);
            renamed.push((std::mem::replace(&mut op.name, name.clone()), name));
        }
    }
    for op in &mut api.http.operations {
        if let OpKind::Callback { parent, .. } = &mut op.kind
            && let Some((_, name)) = renamed.iter().find(|(old, _)| old == parent)
        {
            *parent = name.clone();
        }
    }
}
