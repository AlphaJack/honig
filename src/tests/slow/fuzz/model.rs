//! The random API that a fuzz case draws: its schemas, operations, parameters, bodies, responses and security.

use crate::settings::{ClientSettings, ServerSettings};

/// The choices of the generator as proptest drew them. Past the end every choice is zero.
#[derive(Debug, Clone)]
struct Rng<'c> {
    choices: &'c [u64],
    at: usize,
}

impl Rng<'_> {
    fn next(&mut self) -> u64 {
        let choice = self.choices.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        choice
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n.max(1)).unwrap_or(1)).unwrap_or(0)
    }

    /// True `percent` times in 100 and never for a zero choice. So shrinking turns options off.
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 >= 100 - percent
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Common,
    Rich,
    V32,
    Composition,
}

#[derive(Debug, Clone)]
pub(super) enum S {
    Str {
        values: Option<Vec<String>>,
        format: Option<&'static str>,
    },
    Int {
        format: Option<&'static str>,
        min: Option<i64>,
        exclusive: bool,
    },
    Num,
    Bool,
    Arr(Box<Self>),
    Map(Box<Self>),
    Obj(Vec<Prop>),
    /// Reference to a named schema.
    Ref(usize),
    /// `allOf: [Ref, Obj]`.
    Extends(usize, Vec<Prop>),
    /// Discriminated `oneOf` of named object schemas; with `default` (3.2).
    OneOf {
        variants: Vec<usize>,
        default: bool,
    },
    /// `anyOf` of its branches.
    AnyOf(Vec<Self>),
    /// `oneOf` with no discriminator.
    Union(Vec<Self>),
    /// `allOf` of two objects. The second declares at least one property of the first.
    Shared(Vec<Prop>, Vec<Prop>),
    /// `anyOf` of its branches with `unevaluatedProperties: false`.
    Unevaluated(Vec<Self>),
    Const(String),
    /// An array with `minItems`, `maxItems` and `uniqueItems`.
    Bounded {
        items: Box<Self>,
        min: Option<u64>,
        max: Option<u64>,
        unique: bool,
    },
    /// A number with `format: decimal` or `decimal128`.
    Decimal(&'static str),
}

#[derive(Debug, Clone)]
pub(super) struct Prop {
    pub(super) name: String,
    pub(super) s: S,
    pub(super) required: bool,
    pub(super) nullable: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Named {
    pub(super) name: String,
    pub(super) s: S,
    /// Variant of a discriminated union: carries `kind` with this tag.
    pub(super) tag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Loc {
    Path,
    Query,
    Header,
    Cookie,
}

#[derive(Debug, Clone)]
pub(super) struct Param {
    pub(super) name: String,
    pub(super) loc: Loc,
    pub(super) s: S,
    pub(super) required: bool,
    /// Query style for arrays / objects as (style, explode).
    pub(super) style: Option<(&'static str, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Media {
    Json,
    Form,
    Multipart,
    Text,
    Sse,
    JsonLines,
}

#[derive(Debug, Clone)]
pub(super) struct Body {
    pub(super) media: Media,
    pub(super) s: S,
    pub(super) required: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Resp {
    pub(super) code: String,
    pub(super) body: Option<(Media, S)>,
    pub(super) headers: Vec<(String, S)>,
}

#[derive(Debug, Clone)]
pub(super) struct Op {
    pub(super) id: String,
    pub(super) method: String,
    pub(super) path: String,
    pub(super) params: Vec<Param>,
    pub(super) body: Option<Body>,
    pub(super) responses: Vec<Resp>,
    pub(super) security: Vec<Vec<usize>>,
    pub(super) querystring: Option<S>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scheme {
    ApiKeyHeader,
    ApiKeyQuery,
    Basic,
    OAuth,
    Bearer,
}

#[derive(Debug, Clone)]
pub(super) struct Api {
    pub(super) schemas: Vec<Named>,
    pub(super) ops: Vec<Op>,
    pub(super) schemes: Vec<Scheme>,
    pub(super) opts: crate::emit::Options,
}

const WORDS: &[&str] =
    &["alpha", "beta", "gamma", "delta", "kind_x", "value", "item", "owner", "label", "count", "next"];

fn word(r: &mut Rng<'_>, i: usize) -> String {
    format!("{}{i}", r.pick(WORDS))
}

fn gen_prim(r: &mut Rng<'_>) -> S {
    match r.below(5) {
        0 => S::Str { values: None, format: r.chance(30).then(|| *r.pick(&["date-time", "uuid", "email"])) },
        1 => {
            let values = (0..=r.below(3)).map(|i| format!("v{i}")).collect();
            S::Str { values: Some(values), format: None }
        }
        2 => S::Int {
            format: r.chance(50).then(|| *r.pick(&["int32", "int64"])),
            min: r.chance(30).then_some(0),
            exclusive: r.chance(50),
        },
        3 => S::Num,
        _ => S::Bool,
    }
}

fn gen_schema(r: &mut Rng<'_>, depth: usize, named: usize, profile: Profile) -> S {
    if profile == Profile::Composition && depth <= 2 && r.chance(40) {
        return gen_composition(r, depth, named);
    }
    let roll = if depth > 2 { 0 } else { r.below(10) };
    match roll {
        0..=3 => gen_prim(r),
        4 => S::Arr(Box::new(gen_schema(r, depth + 1, named, profile))),
        5 => S::Map(Box::new(gen_prim(r))),
        6 | 7 => S::Obj(gen_props(r, depth + 1, named, profile)),
        _ if named > 0 => S::Ref(r.below(named)),
        _ => gen_prim(r),
    }
}

/// Gives each object branch of a union a required property of its own: Honig refuses object branches that no keyword
/// tells apart.
fn apart(branches: Vec<S>) -> Vec<S> {
    let tag = |i: usize| Prop { name: format!("branch{i}"), s: S::Bool, required: true, nullable: false };
    let tagged = |i: usize, mut props: Vec<Prop>| {
        props.push(tag(i));
        props
    };
    branches
        .into_iter()
        .enumerate()
        .map(|(i, b)| match b {
            S::Obj(props) => S::Obj(tagged(i, props)),
            S::Ref(n) => S::Extends(n, vec![tag(i)]),
            S::Extends(n, props) => S::Extends(n, tagged(i, props)),
            S::Shared(first, second) => S::Shared(first, tagged(i, second)),
            other @ (S::Str { .. }
            | S::Int { .. }
            | S::Num
            | S::Bool
            | S::Arr(_)
            | S::Map(_)
            | S::OneOf { .. }
            | S::AnyOf(_)
            | S::Union(_)
            | S::Unevaluated(_)
            | S::Const(_)
            | S::Bounded { .. }
            | S::Decimal(_)) => other,
        })
        .collect()
}

fn gen_composition(r: &mut Rng<'_>, depth: usize, named: usize) -> S {
    let profile = Profile::Composition;
    let n = 2 + r.below(2);
    match r.below(8) {
        0 => S::AnyOf(apart((0..n).map(|_| gen_schema(r, depth + 1, named, profile)).collect())),
        1 => S::Union(apart((0..n).map(|_| gen_schema(r, depth + 1, named, profile)).collect())),
        2 => {
            let mut first = gen_props(r, depth + 1, named, profile);
            let mut second = gen_props(r, depth + 1, named, profile);
            let mut shared = r.pick(&first).clone();
            shared.required = r.chance(50);
            // A property that both members require with types in no common is refused: another schema stays optional.
            if r.chance(30) {
                shared.s = gen_schema(r, depth + 1, named, profile);
                shared.required = false;
                first.iter_mut().filter(|p| p.name == shared.name).for_each(|p| p.required = false);
            }
            second.retain(|p| p.name != shared.name);
            second.push(shared);
            S::Shared(first, second)
        }
        3 => S::Unevaluated(apart(
            (0..n)
                .map(|_| {
                    if named > 0 && r.chance(50) {
                        S::Ref(r.below(named))
                    } else {
                        S::Obj(gen_props(r, depth + 1, named, profile))
                    }
                })
                .collect(),
        )),
        4 => S::Const(word(r, 0)),
        5 => {
            let min = r.chance(50).then(|| r.below(3) as u64);
            let max = r.chance(50).then(|| min.unwrap_or(0) + 1 + r.below(4) as u64);
            S::Bounded { items: Box::new(gen_schema(r, depth + 1, named, profile)), min, max, unique: r.chance(50) }
        }
        6 => S::Decimal(r.pick(&["decimal", "decimal128"])),
        _ => S::Str { values: None, format: Some(r.pick(&crate::ir::types::Format::ALL).name()) },
    }
}

fn gen_props(r: &mut Rng<'_>, depth: usize, named: usize, profile: Profile) -> Vec<Prop> {
    (0..=r.below(4))
        .map(|i| Prop {
            name: word(r, i),
            s: gen_schema(r, depth, named, profile),
            required: r.chance(50),
            nullable: profile != Profile::Common && r.chance(25),
        })
        .collect()
}

/// Returns the names of the properties that named schema `i` declares, through the bases that it extends.
fn declared(schemas: &[Named], i: usize) -> Vec<String> {
    let names = |props: &[Prop]| props.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    if let S::Extends(base, props) = &schemas[i].s {
        return [declared(schemas, *base), names(props)].concat();
    }
    if let S::Obj(props) = &schemas[i].s { names(props) } else { vec![] }
}

pub(super) fn gen_api(choices: &[u64], profile: Profile) -> Api {
    let mut r = Rng { choices, at: 0 };
    let mut schemas: Vec<Named> = vec![];
    for i in 0..=r.below(5) {
        let s = match r.below(6) {
            0 if i > 0 => {
                let base = r.below(i);
                let mut props = gen_props(&mut r, 1, i, profile);
                // A property of the base again, of another type, would leave no value.
                let inherited = declared(&schemas, base);
                props.retain(|p| !inherited.contains(&p.name));
                S::Extends(base, props)
            }
            _ => S::Obj(gen_props(&mut r, 1, i, profile)),
        };
        schemas.push(Named { name: format!("Model{i}"), s, tag: None });
    }
    // Self-recursion through an optional array: `children: [Self]`.
    let me = schemas.len() - 1;
    if r.chance(40)
        && let Some(S::Obj(props)) = schemas.last_mut().map(|n| &mut n.s)
    {
        props.push(Prop { name: "children".into(), s: S::Arr(Box::new(S::Ref(me))), required: false, nullable: false });
    }
    if profile != Profile::Common && r.chance(60) {
        let base = schemas.len();
        let n = 2 + r.below(2);
        for v in 0..n {
            let mut props = gen_props(&mut r, 2, base, profile);
            props.retain(|p| p.name != "kind");
            props.push(Prop {
                name: "kind".into(),
                s: S::Str { values: None, format: None },
                required: true,
                nullable: false,
            });
            schemas.push(Named { name: format!("Variant{v}"), s: S::Obj(props), tag: Some(format!("t{v}")) });
        }
        let variants = (base..base + n).collect();
        schemas.push(Named {
            name: "Union".into(),
            s: S::OneOf { variants, default: profile == Profile::V32 && r.chance(50) },
            tag: None,
        });
    }
    let schemes = {
        let mut all = vec![Scheme::ApiKeyHeader, Scheme::ApiKeyQuery, Scheme::Basic, Scheme::OAuth];
        if profile != Profile::Common {
            all.push(Scheme::Bearer);
        }
        all.retain(|_| r.chance(50));
        all
    };
    let mut ops = vec![];
    let schemas = if profile == Profile::Composition { recursive_unions(&mut r, schemas) } else { schemas };
    let named = schemas.len();
    for i in 0..=r.below(5) {
        ops.push(gen_op(&mut r, i, named, &schemes, profile));
    }
    if profile == Profile::V32 {
        let mut q = gen_op(&mut r, ops.len(), named, &schemes, profile);
        q.method = "query".into();
        q.params.retain(|p| p.loc != Loc::Query);
        q.querystring = Some(S::Obj(
            (0..=r.below(3))
                .map(|i| Prop { name: word(&mut r, i), s: gen_prim(&mut r), required: false, nullable: false })
                .collect(),
        ));
        q.body = None;
        ops.push(q);
        let mut extra = gen_op(&mut r, ops.len(), named, &schemes, profile);
        extra.method = "PURGE".into();
        ops.push(extra);
    }
    let opts = if profile == Profile::Composition { gen_options(&mut r) } else { crate::emit::Options::default() };
    Api { schemas, ops, schemes, opts }
}

/// A JSON-like `anyOf` of text or an array of itself, and a `oneOf` tree whose branch contains its own children.
fn recursive_unions(r: &mut Rng<'_>, mut schemas: Vec<Named>) -> Vec<Named> {
    if r.chance(50) {
        let me = schemas.len();
        let text = S::Str { values: None, format: None };
        schemas.push(Named { name: "Node".into(), s: S::AnyOf(vec![text, S::Arr(Box::new(S::Ref(me)))]), tag: None });
    }
    if r.chance(50) {
        let me = schemas.len();
        let leaf = Prop { name: "value".into(), s: S::Num, required: true, nullable: false };
        let kids = Prop { name: "kids".into(), s: S::Arr(Box::new(S::Ref(me))), required: true, nullable: false };
        schemas.push(Named {
            name: "Tree".into(),
            s: S::Union(vec![S::Obj(vec![leaf]), S::Obj(vec![kids])]),
            tag: None,
        });
    }
    schemas
}

/// Every choice at zero gives the default options.
fn gen_options(r: &mut Rng<'_>) -> crate::emit::Options {
    let (client, server, keep_unknown) = (!r.chance(20), !r.chance(30), r.chance(50));
    let (allow_unknown_values, allow_unimplemented) = (r.chance(50), r.chance(30));
    let mut o = crate::emit::Options {
        client: client.then_some(ClientSettings { allow_unknown_values }),
        server: server.then_some(ServerSettings { allow_unimplemented }),
        keep_unknown,
        ..crate::emit::Options::default()
    };
    let libs = &mut o.rust.libs;
    libs.uuid = r.chance(50);
    libs.url = r.chance(50);
    libs.ipnet = r.chance(50);
    libs.jiff = r.chance(50);
    o
}

fn gen_op(r: &mut Rng<'_>, i: usize, named: usize, schemes: &[Scheme], profile: Profile) -> Op {
    let methods: &[&str] = &["get", "post", "put", "delete", "patch"];
    let method = (*r.pick(methods)).to_owned();
    let mut params = vec![];
    let mut path = format!("/r{i}");
    for p in 0..r.below(3) {
        let name = format!("p{p}");
        path.push_str(&format!("/{{{name}}}"));
        params.push(Param {
            name,
            loc: Loc::Path,
            s: S::Str { values: None, format: None },
            required: true,
            style: None,
        });
    }
    path.push_str(&format!("/leaf{i}"));
    for q in 0..r.below(4) {
        let mut locs = vec![Loc::Query, Loc::Header];
        if profile != Profile::Common {
            locs.push(Loc::Cookie);
        }
        let loc = *r.pick(&locs);
        let (s, style) = if loc == Loc::Query && r.chance(40) {
            let styles: &[(&str, bool)] =
                &[("form", true), ("form", false), ("pipeDelimited", false), ("spaceDelimited", false)];
            (S::Arr(Box::new(prim_no_enum(r))), Some(*r.pick(styles)))
        } else if loc == Loc::Query && profile != Profile::Common && r.chance(20) {
            let props = (0..=r.below(3))
                .map(|j| Prop { name: format!("f{j}"), s: prim_no_enum(r), required: false, nullable: false })
                .collect();
            (S::Obj(props), Some(("deepObject", true)))
        } else {
            (prim_no_enum(r), None)
        };
        let name = match loc {
            Loc::Header => format!("X-Q{q}"),
            Loc::Path | Loc::Query | Loc::Cookie => format!("q{q}"),
        };
        params.push(Param { name, loc, s, required: r.chance(40), style });
    }
    let body = (method != "get" && method != "delete" && r.chance(70)).then(|| {
        let media = *r.pick(&[Media::Json, Media::Json, Media::Form, Media::Multipart]);
        let s = match media {
            Media::Json if named > 0 && r.chance(60) => S::Ref(r.below(named)),
            Media::Json => gen_schema(r, 1, named, profile),
            Media::Form | Media::Multipart | Media::Text | Media::Sse | Media::JsonLines => S::Obj(
                (0..=r.below(3))
                    .map(|j| Prop {
                        name: format!("f{j}"),
                        s: prim_no_enum(r),
                        required: r.chance(50),
                        nullable: false,
                    })
                    .collect(),
            ),
        };
        Body { media, s, required: r.chance(60) }
    });
    let responses = gen_responses(r, named, profile);
    let security = if schemes.is_empty() || r.chance(40) {
        vec![]
    } else {
        (0..=r.below(2)).map(|_| vec![r.below(schemes.len())]).collect()
    };
    Op { id: format!("op{i}"), method, path, params, body, responses, security, querystring: None }
}

fn gen_responses(r: &mut Rng<'_>, named: usize, profile: Profile) -> Vec<Resp> {
    let mut codes: Vec<String> = vec!["200".into()];
    for c in ["201", "204", "400", "404", "default"] {
        if r.chance(30) {
            codes.push(c.into());
        }
    }
    if profile != Profile::Common && r.chance(30) {
        codes.push("5XX".into());
    }
    codes
        .into_iter()
        .map(|code| {
            let body = (code != "204").then_some(()).and_then(|()| {
                if !r.chance(70) {
                    return None;
                }
                let media = match profile {
                    Profile::V32 if r.chance(30) => *r.pick(&[Media::Sse, Media::JsonLines]),
                    Profile::Rich | Profile::V32 | Profile::Composition if r.chance(15) => Media::Text,
                    Profile::Common | Profile::Rich | Profile::V32 | Profile::Composition => Media::Json,
                };
                let s = match media {
                    Media::Sse => S::Obj(vec![
                        Prop {
                            name: "event".into(),
                            s: S::Str { values: None, format: None },
                            required: false,
                            nullable: false,
                        },
                        Prop {
                            name: "data".into(),
                            s: S::Str { values: None, format: None },
                            required: true,
                            nullable: false,
                        },
                    ]),
                    Media::Text => S::Str { values: None, format: None },
                    Media::Json | Media::JsonLines | Media::Form | Media::Multipart if named > 0 && r.chance(60) => {
                        S::Ref(r.below(named))
                    }
                    Media::Json | Media::JsonLines | Media::Form | Media::Multipart => gen_schema(r, 1, named, profile),
                };
                Some((media, s))
            });
            let headers = (0..r.below(2)).map(|h| (format!("X-R{h}"), prim_no_enum(r))).collect();
            Resp { code, body, headers }
        })
        .collect()
}

fn prim_no_enum(r: &mut Rng<'_>) -> S {
    match r.below(4) {
        0 => S::Str { values: None, format: None },
        1 => S::Int { format: Some("int64"), min: None, exclusive: false },
        2 => S::Num,
        _ => S::Bool,
    }
}
