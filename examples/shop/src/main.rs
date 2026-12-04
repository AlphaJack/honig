//! The server of the honey shop and a client for its internal API.
//!
//! 1. `cargo run -p shop -- serve` serves the public API on `http://127.0.0.1:3000/api/v1` and the internal one on
//!    `http://127.0.0.1:3000/api/internal/v1`. It prints one wide event per request. The bearer token of the staff is
//!    `SHOP_TOKEN` or `--token`. Without one the server prints the token that it accepts.
//! 2. In another terminal the other commands call it with the generated client:
//!    `cargo run -p shop -- add "Acacia honey" --kind jar --sku ACA-0001 --raw`,
//!    `cargo run -p shop -- list --limit 10` and `cargo run -p shop -- get 0`.

// ANCHOR: allocator
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;
// ANCHOR_END: allocator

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
