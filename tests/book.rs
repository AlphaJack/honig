//! The examples of the book print what their pages show: each `$ cargo run --package shop --example <name>` block of
//! `docs/book/src` runs that example and compares its output with the lines below the command.

#![expect(clippy::disallowed_methods, reason = "reads the book and runs its examples")]

use std::path::Path;
use std::process::Command;

/// The command that runs an example of the shop, up to its name.
const RUN: &str = "$ cargo run --package shop --example ";

#[test]
#[ignore = "compiles the shop"]
fn each_example_prints_what_its_page_shows() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut pages: Vec<_> = std::fs::read_dir(root.join("docs").join("book").join("src"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    pages.sort();
    let mut ran = 0;
    for page in pages {
        let text = std::fs::read_to_string(&page).unwrap();
        for block in text.split(RUN).skip(1) {
            let (name, rest) = block.split_once('\n').unwrap();
            let shown = rest.split("```").next().unwrap().trim_end();
            let run = Command::new(env!("CARGO"))
                .args(["run", "--quiet", "-p", "shop", "--example", name])
                .current_dir(root)
                .env("CARGO_TARGET_DIR", Path::new(env!("CARGO_TARGET_TMPDIR")).join("book-examples"))
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "{}: example {name} failed:\n{stderr}", page.display());
            let printed = String::from_utf8(run.stdout).unwrap();
            assert_eq!(printed.trim_end(), shown, "{}: example {name} prints other lines", page.display());
            ran += 1;
        }
    }
    assert!(ran > 0, "no page runs an example");
}
