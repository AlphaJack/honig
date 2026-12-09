//! The server of the honey shop and a client for its internal API.
//!
//! 1. `cargo run --package shop -- serve` serves the public API on `http://127.0.0.1:3000/api/v1` and the internal one on
//!    `http://127.0.0.1:3000/api/internal/v1`. It prints one wide event per request. The bearer token of the staff is
//!    `SHOP_TOKEN` or `--token`. Without one the server makes one and prints it. The token of a service of the shop,
//!    which may read and not write, is `SHOP_SERVICE_TOKEN` or `serve --service-token`. Without one no service passes.
//!    The secret of the TLS terminator in front is `SHOP_PROXY_SECRET` or `serve --proxy-secret`. Without one no
//!    client certificate passes.
//! 2. In another terminal the other commands call it with the generated client:
//!    `cargo run --package shop -- add "Acacia honey" --kind jar --sku ACA-0001 --raw`,
//!    `cargo run --package shop -- list --limit 10` and `cargo run --package shop -- get 0`.

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let stop = async {
        tokio::signal::ctrl_c().await.ok();
    };
    match shop::cli::run(std::env::args(), &mut std::io::stdout(), stop).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
