//! The output of each example of the shop, under `docs/book/src/generated/run`: the command and what it prints. The
//! page of the example includes that file, so the page cannot drift from the program. A stale file is rewritten and
//! the test fails. Commit the new file.

#![expect(clippy::disallowed_methods, reason = "runs the examples and writes their output for the book")]

use std::path::{Path, PathBuf};
use std::process::Command;

/// The arguments of `cargo` that run an example of the shop, up to its name.
const RUN: [&str; 4] = ["run", "--package", "shop", "--example"];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn out_dir() -> PathBuf {
    root().join("docs").join("book").join("src").join("generated").join("run")
}

/// The names of the examples of the shop, sorted.
fn examples() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root().join("examples").join("shop").join("examples"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The command of the example `name` and what it prints, as its page shows them.
fn output(name: &str) -> String {
    let run = Command::new(env!("CARGO"))
        .args(RUN)
        .args([name, "--quiet"])
        .current_dir(root())
        .env("CARGO_TARGET_DIR", Path::new(env!("CARGO_TARGET_TMPDIR")).join("book-examples"))
        .output()
        .unwrap();
    assert!(run.status.success(), "example {name} failed:\n{}", String::from_utf8_lossy(&run.stderr));
    let printed = String::from_utf8(run.stdout).unwrap();
    format!("$ cargo {} {name}\n{}\n", RUN.join(" "), printed.trim_end())
}

#[test]
#[ignore = "compiles the shop"]
fn each_example_writes_the_output_that_its_page_includes() {
    let out = out_dir();
    std::fs::create_dir_all(&out).unwrap();
    let names = examples();
    let mut stale = vec![];
    for name in &names {
        let path = out.join(format!("{name}.console"));
        let text = output(name);
        if std::fs::read_to_string(&path).ok().as_ref() != Some(&text) {
            std::fs::write(&path, text).unwrap();
            stale.push(name.clone());
        }
    }
    for entry in std::fs::read_dir(&out).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if !names.contains(&name) {
            std::fs::remove_file(&path).unwrap();
            stale.push(name);
        }
    }
    let pages: String = std::fs::read_dir(root().join("docs").join("book").join("src"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect();
    let unshown: Vec<&String> = names
        .iter()
        .filter(|name| !pages.contains(&format!("{{{{#include generated/run/{name}.console}}}}")))
        .collect();
    assert!(unshown.is_empty(), "no page includes the output of these examples: {unshown:?}");
    assert!(stale.is_empty(), "rewrote stale outputs in docs/book/src/generated/run: {stale:?}");
}
