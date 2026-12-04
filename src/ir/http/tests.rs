use crate::ir::names::Name;

/// Variant names are API: the reason phrases of the `http` crate must keep giving the names users match on. A
/// phrase that it renames fails here before it renames a variant in generated code.
#[test]
fn statuses_keep_their_variant_names() {
    let names = [
        (200, "Ok"),
        (203, "NonAuthoritativeInformation"),
        (207, "MultiStatus"),
        (226, "ImUsed"),
        (414, "UriTooLong"),
        (413, "PayloadTooLarge"),
        (418, "I M A Teapot"),
        (422, "UnprocessableEntity"),
        (505, "HttpVersionNotSupported"),
        (599, "Status599"),
    ];
    for (code, name) in names {
        assert_eq!(super::status_name(code), Name::new(name), "{code}");
    }
    assert_eq!(super::range_name(4), Name::new("ClientError"));
    assert_eq!(super::range_name(9), Name::new("Status9XX"));
}
