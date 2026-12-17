//! Version-aware property tests. proptest builds a random API and writes it out as Swagger 2.0, `OpenAPI` 3.0, 3.1
//! and 3.2 by the rules of each version. For every API:
//!
//! 1. each written document is valid and loads with no error diagnostic
//! 2. the typed model roundtrips losslessly
//! 3. every version yields the same IR (operations, parameters, bodies, responses, security), so the upgraders
//!    preserve meaning
//! 4. the generator does not panic
//!
//! Profiles:
//!
//! - `common`: what 2.0 can express, compared across all four versions
//! - `rich`: 3.x only with oneOf and discriminator, nullable, cookies, deepObject and status ranges
//! - `v32`: query, additionalOperations, querystring, itemSchema streams and defaultMapping
//! - `composition`: 3.1 and 3.2 with anyOf, undiscriminated and nested oneOf, allOf members that declare the same
//!   property, `unevaluatedProperties`, `const`, bounded and unique arrays, recursive unions, every format, and random
//!   generator options
//!
//! The generator draws its choices from a list of numbers that proptest draws. A failing API shrinks with that list.
//! Every choice moves toward zero, the smallest one (one schema, one operation, no option). `PROPTEST_CASES` runs more.

use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestCaseError, TestRunner};

use crate::diag::Level;

mod model;
mod write;
use model::{Profile, gen_api};
use write::{V, write};
/// Version-independent summary of what the generator will emit.
fn summary(api: &crate::ir::Api) -> String {
    let mut out = String::new();
    let mut ops: Vec<&crate::ir::http::Operation> = api.http.operations.iter().collect();
    ops.sort_by(|a, b| a.name.cmp(&b.name));
    for op in ops {
        out.push_str(&format!("{} {} {}", crate::emit::rust::names::snake(&op.name), op.method, op.path));
        out.push('\n');
        let mut ps: Vec<String> = op
            .params
            .iter()
            .map(|p| {
                format!(
                    "  param {} {:?} {:?}/{} kind={:?}",
                    p.wire,
                    p.location,
                    p.style,
                    p.explode,
                    api.types.kind_of(&p.ty)
                )
            })
            .collect();
        ps.sort();
        for p in ps {
            out.push_str(&p);
            out.push('\n');
        }
        if let Some(b) = &op.body {
            let media: Vec<String> = b.contents.iter().map(|c| format!("{}:{:?}", c.media, c.kind)).collect();
            out.push_str(&format!("  body req={} {}", b.required, media.join(",")));
            out.push('\n');
        }
        for r in &op.responses {
            let media: Vec<String> =
                r.contents.iter().map(|c| format!("{}:{:?}:{:?}", c.media, c.kind, api.types.kind_of(&c.ty))).collect();
            let hs: Vec<&str> = r.headers.iter().map(|h| &*h.wire).collect();
            out.push_str(&format!("  resp {:?} [{}] headers={hs:?}", r.status, media.join(",")));
            out.push('\n');
        }
        out.push_str(&format!("  security {:?}", op.security));
        out.push('\n');
    }
    out
}

fn check(choices: &[u64], profile: Profile) -> Result<(), String> {
    let api = gen_api(choices, profile);
    let versions: &[V] = match profile {
        Profile::Common => &[V::V20, V::V30, V::V31, V::V32],
        Profile::Rich => &[V::V30, V::V31, V::V32],
        Profile::V32 => &[V::V32],
        Profile::Composition => &[V::V31, V::V32],
    };
    let mut summaries: Vec<(V, String)> = vec![];
    // The IR of each version that was emitted. Emitting is a function of the IR, so an IR seen before is not emitted
    // again. Versions before 3.1 always give the same IR, and later ones often do.
    let mut emitted: Vec<String> = vec![];
    for &v in versions {
        let doc = write(&api, v);
        let text = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        let loaded = crate::load::load_str(&text);
        let errors: Vec<String> =
            loaded.diagnostics.iter().filter(|d| d.level == Level::Error).map(ToString::to_string).collect();
        if !errors.is_empty() {
            let text = serde_json::to_string_pretty(&doc).unwrap_or(text);
            return Err(format!("{v:?}: valid document rejected: {errors:?}\n{text}"));
        }
        let Some(model) = loaded.model.clone() else { return Err(format!("{v:?}: no model")) };
        if Some(crate::spec::to_value(&model)) != loaded.value {
            return Err(format!("{v:?}: model roundtrip is lossy"));
        }
        let rdoc = loaded.doc().ok_or("no doc")?;
        let generated = std::panic::catch_unwind(|| {
            let mut d = crate::diag::Diagnostics::default();
            let ir = crate::generate::build_ir(
                &rdoc,
                loaded.source == Some(crate::version::Version::V20),
                &api.opts,
                &mut d,
            );
            let key = format!("{ir:?}");
            let files = if emitted.contains(&key) {
                Ok(0)
            } else {
                crate::emit::rust::print(crate::emit::rust::trees(&ir, &api.opts)).map(|(files, _)| files.len())
            };
            (ir, key, files)
        });
        match generated {
            Err(_) => return Err(format!("{v:?}: the generator panicked")),
            Ok((_, _, Err(e))) => return Err(format!("{v:?}: {e}")),
            Ok((ir, key, Ok(_))) => {
                summaries.push((v, summary(&ir)));
                if !emitted.contains(&key) {
                    emitted.push(key);
                }
            }
        }
    }
    if let Some((first_v, first)) = summaries.first() {
        for (v, s) in &summaries[1..] {
            if s != first {
                let diff: Vec<String> = first
                    .lines()
                    .zip(s.lines())
                    .filter(|(a, b)| a != b)
                    .take(4)
                    .map(|(a, b)| format!("  {first_v:?}: {a}\n  {v:?}: {b}"))
                    .collect();
                return Err(format!("IR differs between {first_v:?} and {v:?}:\n{}", diff.join("\n")));
            }
        }
    }
    Ok(())
}

/// The most choices one API uses: more are never drawn.
const CHOICES: usize = 1024;

fn choices() -> impl Strategy<Value = Vec<u64>> {
    proptest::collection::vec(any::<u64>(), 0..CHOICES)
}

/// Cases of each profile. The seed is fixed, so CI fails only on a change. A failure is saved in
/// `proptest-regressions` and replayed first.
const CASES: u32 = 64;

fn fuzz(profile: Profile) {
    let config = ProptestConfig {
        cases: CASES,
        rng_seed: RngSeed::Fixed(0),
        source_file: Some(file!()),
        ..ProptestConfig::default()
    };
    TestRunner::new(config).run(&choices(), |c| check(&c, profile).map_err(TestCaseError::fail)).unwrap();
}

#[test]
fn common_profile_across_v20_v30_v31_v32() {
    fuzz(Profile::Common);
}

#[test]
fn rich_profile_across_v30_v31_v32() {
    fuzz(Profile::Rich);
}

#[test]
fn v32_only_features() {
    fuzz(Profile::V32);
}

#[test]
fn composition_across_v31_v32() {
    fuzz(Profile::Composition);
}
