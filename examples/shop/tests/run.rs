//! The whole program, started as `main` starts it and stopped as a signal stops it.

use std::io::Write;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Sends each line that the program writes.
struct Lines(Sender<String>, Vec<u8>);

impl Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.1.extend_from_slice(buf);
        while let Some(end) = self.1.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.1.drain(..=end).collect();
            self.0.send(String::from_utf8_lossy(&line).trim_end().to_owned()).map_err(std::io::Error::other)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The command line `args` after the program name.
fn args(args: &[&str]) -> Vec<String> {
    ["shop"].iter().chain(args).map(|a| (*a).to_owned()).collect()
}

/// The next line that the program writes.
async fn next(lines: Receiver<String>) -> (String, Receiver<String>) {
    tokio::task::spawn_blocking(move || (lines.recv().unwrap(), lines)).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shop_serves_until_it_is_stopped() {
    let (sent, lines) = channel();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let stopped = async {
            stopped.await.ok();
        };
        shop::cli::run(args(&["--addr", "127.0.0.1:0", "--token", "secret", "serve"]), &mut Lines(sent, vec![]), stopped)
            .await
    });
    let (ready, _) = next(lines).await;
    let addr = ready.strip_prefix("serving the honey shop on http://").expect(&ready);

    let mut listed = vec![];
    let list = args(&["--addr", addr, "--token", "secret", "list"]);
    shop::cli::run(list, &mut listed, std::future::pending()).await.unwrap();
    assert_eq!(String::from_utf8(listed).unwrap().trim_end(), "[]");
    let listed_again = args(&["--addr", addr, "--token", "secret", "list"]);
    shop::cli::run(listed_again, &mut vec![], std::future::pending()).await.unwrap();
    let missing = args(&["--addr", addr, "--token", "secret", "get", "7"]);
    assert!(shop::cli::run(missing, &mut vec![], std::future::pending()).await.is_err());

    let metrics = reqwest::get(format!("http://{addr}/metrics")).await.unwrap().text().await.unwrap();
    let count = |labels: &str| format!("http_server_request_duration_seconds_count{{{labels}}} ");
    assert!(
        metrics.contains(&(count(r#"operation="list_products",http_response_status_code="200""#) + "2\n")),
        "{metrics}"
    );
    assert!(
        metrics.contains(&(count(r#"operation="get_product",http_response_status_code="404""#) + "1\n")),
        "{metrics}"
    );

    for (line, shown) in tutorial_commands() {
        let line = line.strip_prefix("SHOP_TOKEN=").unwrap();
        let (token, line) = line.split_once(" cargo run -p shop -- ").unwrap();
        let mut command = args(&["--addr", addr, "--token", token]);
        command.extend(words(line));
        let mut out = vec![];
        let printed = match shop::cli::run(command, &mut out, std::future::pending()).await {
            Ok(()) => String::from_utf8(out).unwrap(),
            Err(e) => format!("Error: {e:?}"),
        };
        assert_eq!(printed.trim_end(), shown, "{line}");
    }

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}

/// Each command of the console block of `tutorial-client.md` and what it prints. A command line that `clap` refuses
/// is left out: it exits the process.
fn tutorial_commands() -> Vec<(String, String)> {
    let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("docs").join("book").join("src");
    let page = std::fs::read_to_string(book.join("tutorial-client.md")).unwrap();
    let block = page.split("```console\n").nth(1).unwrap().split("```").next().unwrap();
    block
        .split("$ ")
        .filter_map(|run| run.split_once('\n'))
        .filter(|(_, shown)| !shown.starts_with("error:"))
        .map(|(line, shown)| (line.to_owned(), shown.trim_end().to_owned()))
        .collect()
}

/// The words of a command line: spaces split them, except inside double quotes.
fn words(line: &str) -> Vec<String> {
    line.split('"')
        .enumerate()
        .flat_map(
            |(i, part)| {
                if i % 2 == 1 { vec![part.to_owned()] } else { part.split_whitespace().map(str::to_owned).collect() }
            },
        )
        .collect()
}
