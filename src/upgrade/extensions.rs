//! Registered extensions (<https://spec.openapis.org/registry/extension/>) that carry a later version's field into
//! an earlier one: each version step promotes the ones of the version it reaches.

use super::Moves;
use crate::diag::Diagnostics;
use crate::json::{MemberName, Pointer, join};
use crate::walk::Obj;

/// Promotes each `(extension, field)` of `obj` at `ptr` to the field unless the object already has it, and records
/// the move in `moves`.
pub(super) fn promote(
    obj: &mut Obj,
    pairs: &[(&str, impl MemberName)],
    ptr: &Pointer,
    diags: &mut Diagnostics,
    moves: &mut Moves,
) {
    for (ext, field) in pairs {
        let field = field.as_ref();
        let Some(v) = obj.remove(*ext) else { continue };
        if obj.contains_key(field) {
            diags.warning(join(ptr, ext), format!("`{ext}` is dropped: `{field}` is set too. Remove `{ext}`"));
        } else {
            obj.insert(field.to_owned(), v);
            moves.push(&join(ptr, ext), join(ptr, field));
        }
    }
}
