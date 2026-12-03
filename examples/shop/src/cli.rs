//! The command line of the shop: its server and a client for its internal API.

use crate::Shop;
use crate::api::internal::{self as api, operations as ops, types};
use crate::api::public;
use crate::telemetry::{Metrics, WideEvents};
use clap::{Parser, Subcommand};
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

/// The honey shop: its server and a client for its internal API.
#[derive(Parser)]
struct Cli {
    /// The address the server listens on and the client connects to
    #[arg(long, global = true, default_value = "127.0.0.1:3000")]
    addr: String,
    /// The bearer token of the staff: the server accepts it and the client sends it
    #[arg(long, global = true, env = "SHOP_TOKEN")]
    token: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve both APIs and print one wide event per request
    Serve,
    /// List the products
    List {
        /// At most this many products (100 at most)
        #[arg(long)]
        limit: Option<types::ListProductsLimit>,
    },
    /// Add a product
    Add {
        name: String,
        #[arg(long, value_enum)]
        kind: Kind,
        /// The stock keeping unit of a jar, such as ACA-0001
        #[arg(long)]
        sku: Option<types::JarSku>,
        /// A jar of raw honey: not heated and not filtered
        #[arg(long)]
        raw: bool,
        /// How many seats a course has
        #[arg(long)]
        seats: Option<i32>,
    },
    /// Show the product with this ID
    Get { id: i64 },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Kind {
    Jar,
    Course,
}

/// Runs the command of the command line `args`, the program name first, and writes what it shows to `out`. A server
/// serves until `shutdown` resolves: it then accepts no new connection and lets the open requests finish.
///
/// A wrong command line exits with its usage, as `clap` does.
///
/// # Errors
/// The server can't listen or a call fails.
pub async fn run(
    args: impl IntoIterator<Item = String>,
    out: &mut (impl Write + Send),
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), Failure> {
    let cli = Cli::parse_from(args);
    let token = cli.token;
    let client = connect(&cli.addr, token.as_deref().unwrap_or(crate::TOKEN))?;
    match cli.command {
        Command::Serve => {
            let shop = match token {
                Some(token) => Shop::default().with_token(token),
                None => {
                    writeln!(out, "token is '{}'", crate::TOKEN)?;
                    Shop::default()
                }
            };
            serve(&cli.addr, shop, out, shutdown).await?;
        }
        Command::List { limit } => {
            let products = list(&client, limit).await?;
            print(out, &products)?;
        }
        Command::Add { name, kind, sku, raw, seats } => {
            let product = match kind {
                Kind::Jar if seats.is_none() => {
                    let raw = raw.then_some(true);
                    types::ProductRequest::Jar(types::JarRequest { sku, raw, ..types::JarRequest::new(name) })
                }
                Kind::Course if sku.is_none() && !raw => types::ProductRequest::Course(types::CourseRequest {
                    seats: seats.into(),
                    ..types::CourseRequest::new(name)
                }),
                _ => return Err("--sku and --raw describe a jar, --seats a course".into()),
            };
            let added = add(&client, product).await?;
            print(out, &added)?;
        }
        Command::Get { id } => {
            let product = get(&client, id).await?;
            print(out, &product)?;
        }
    }
    Ok(())
}

// ANCHOR: server
async fn serve(
    addr: &str,
    shop: Shop,
    out: &mut impl Write,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let metrics = Metrics::default();
    tracing::subscriber::set_global_default(telemetry(metrics.clone())).map_err(std::io::Error::other)?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let address = listener.local_addr()?;
    writeln!(out, "serving the honey shop on http://{address}")?;
    let router = router(shop, metrics);
    axum::serve(listener, router).with_graceful_shutdown(shutdown).await
}

/// Both APIs of one shop, each under the path of its description, and the metrics of their requests on `/metrics`.
fn router(shop: Shop, metrics: Metrics) -> axum::Router {
    let shop = Arc::new(shop);
    let public_server = public::Server::new(Arc::clone(&shop));
    let internal_server = api::Server::new(shop);
    axum::Router::new()
        .nest_service("/api/v1", public_server.into_service())
        .nest_service("/api/internal/v1", internal_server.into_service())
        .route("/metrics", axum::routing::get(move || std::future::ready(metrics.render())))
}
// ANCHOR_END: server

// ANCHOR: telemetry
/// Prints one JSON line per request: every failed request, every request slower than 100 ms and one in ten others.
/// Counts every request in `metrics`.
fn telemetry(metrics: Metrics) -> impl tracing::Subscriber {
    use tracing_subscriber::layer::SubscriberExt as _;
    let wide_events = WideEvents::new(|line| println!("{line}"), Duration::from_millis(100), 10);
    tracing_subscriber::registry().with(wide_events).with(metrics)
}
// ANCHOR_END: telemetry

// ANCHOR: client
/// Connects to the internal API at `addr` with the bearer token `token`.
fn connect(addr: &str, token: &str) -> Result<api::Client, api::ClientError> {
    let transport = honig::ReqwestTransport::new(format!("http://{addr}/api/internal/v1"))?;
    Ok(api::Client::new(transport).with_bearer(token))
}
// ANCHOR_END: client

/// Returns at most `limit` products.
async fn list(client: &api::Client, limit: Option<types::ListProductsLimit>) -> Result<Vec<types::Product>, Failure> {
    let params = ops::list_products::Params { limit, ..ops::list_products::Params::new() };
    match client.list_products(params).await? {
        ops::list_products::Response::Ok { body, .. } => Ok(body),
        ops::list_products::Response::Default { status, body } => Err(answer(status.as_u16(), &body).into()),
    }
}

/// Adds `product` to the catalog and returns it as the server stored it, with its ID.
async fn add(client: &api::Client, product: types::ProductRequest) -> Result<types::Product, Failure> {
    match client.create_product(ops::create_product::Params::new(product)).await? {
        ops::create_product::Response::Created(product) => Ok(product),
        ops::create_product::Response::Forbidden(error) => Err(error.message.into()),
        ops::create_product::Response::Default { status, body } => Err(answer(status.as_u16(), &body).into()),
    }
}

// ANCHOR: get
/// Any error of a command: a failed call, or a response that is not the success.
pub type Failure = Box<dyn std::error::Error + Send + Sync>;

/// Returns the product with this ID.
async fn get(client: &api::Client, id: i64) -> Result<types::Product, Failure> {
    match client.get_product(ops::get_product::Params::new(id)).await? {
        ops::get_product::Response::Ok { body, .. } => Ok(body),
        ops::get_product::Response::NotFound(error) => Err(error.message.into()),
        // This call sends no `If-None-Match`: the client refuses a `304` to it as an unexpected status.
        ops::get_product::Response::NotModified { .. } => Err("not modified".into()),
    }
}
// ANCHOR_END: get

/// Writes `value` as JSON.
fn print(out: &mut impl Write, value: &impl serde::Serialize) -> Result<(), Failure> {
    let json = serde_json::to_string_pretty(value)?;
    writeln!(out, "{json}")?;
    Ok(())
}

/// An error that the server answered with.
fn answer(status: u16, error: &types::Error) -> String {
    format!("{status}: {}", error.message)
}
