//! The whole program, started as `main` starts it and stopped as a signal stops it.

use std::io::Write;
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
    std::iter::once("shop").chain(args.iter().copied()).map(str::to_owned).collect()
}

/// The next line that the program writes.
async fn next(lines: Receiver<String>) -> Result<(String, Receiver<String>), Box<dyn std::error::Error>> {
    let (line, lines) = tokio::task::spawn_blocking(move || (lines.recv(), lines)).await?;
    Ok((line?, lines))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shop_serves_until_it_is_stopped() {
    let (sent, lines) = channel();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let stopped = async {
            stopped.await.ok();
        };
        shop::cli::run(
            args(&["--addr", "127.0.0.1:0", "--token", "secret", "serve", "--metrics-addr", "127.0.0.1:0"]),
            &mut Lines(sent, vec![]),
            stopped,
        )
        .await
    });
    let (metrics_ready, lines) = next(lines).await.unwrap();
    let metrics_url = metrics_ready.strip_prefix("serving the metrics on ").expect(&metrics_ready);
    let (ready, _) = next(lines).await.unwrap();
    let addr = ready.strip_prefix("serving the honey shop on http://").expect(&ready);

    let mut listed = vec![];
    let list = args(&["--addr", addr, "--token", "secret", "list"]);
    shop::cli::run(list, &mut listed, std::future::pending()).await.unwrap();
    assert_eq!(String::from_utf8(listed).unwrap().trim_end(), "[]");
    let listed_again = args(&["--addr", addr, "--token", "secret", "list"]);
    shop::cli::run(listed_again, &mut vec![], std::future::pending()).await.unwrap();
    let missing = args(&["--addr", addr, "--token", "secret", "get", "7"]);
    assert!(shop::cli::run(missing, &mut vec![], std::future::pending()).await.is_err());

    // The public listener does not show the metrics.
    let public_metrics = reqwest::get(format!("http://{addr}/metrics")).await.unwrap();
    assert_eq!(public_metrics.status(), reqwest::StatusCode::NOT_FOUND);
    let metrics = reqwest::get(metrics_url).await.unwrap().text().await.unwrap();
    let count = |labels: &str| format!("http_server_request_duration_seconds_count{{{labels}}} ");
    assert!(
        metrics.contains(&(count(r#"operation="list_products",http_response_status_code="200""#) + "2\n")),
        "{metrics}"
    );
    assert!(
        metrics.contains(&(count(r#"operation="get_product",http_response_status_code="404""#) + "1\n")),
        "{metrics}"
    );

    // An address gets 10 attempts a minute at the token endpoint, and then 429.
    let client = reqwest::Client::new();
    let mut statuses = vec![];
    for _ in 0..11 {
        let attempt = (client.post(format!("http://{addr}/api/v1/oauth/token")))
            .header("content-type", "application/x-www-form-urlencoded")
            .body("grant_type=password");
        statuses.push(attempt.send().await.unwrap().status().as_u16());
    }
    assert_eq!(statuses, [[400; 10].as_slice(), &[429]].concat());

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}
