//! The benches of `tests/cost` build in release on every pull request that they judge, so they build only the fixtures
//! that they measure.

use std::fs;

use super::support::root;

#[test]
fn the_benches_do_not_build_every_fixture() {
    let text = fs::read_to_string(root().join("tests").join("cost").join("Cargo.toml")).unwrap();
    let manifest: toml_edit::DocumentMut = text.parse().unwrap();
    for table in ["dependencies", "dev-dependencies"] {
        for krate in ["e2e", "shop"] {
            assert!(manifest[table].get(krate).is_none(), "`{table}` of tests/cost builds `{krate}` for every bench");
        }
    }
}
