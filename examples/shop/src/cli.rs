//! The command line of the shop: its server and a client for its internal API.

use crate::api::internal::{self as api, operations as ops, types};
use crate::api::public;
use crate::telemetry::{Metrics, WideEvents};
use crate::{Shop, layers};
use clap::{Parser, Subcommand};
use honig::ReqwestTransport;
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
    Serve {
        /// The bearer token of a service of the shop, which may read and not write. Without it no service passes
        #[arg(long, env = "SHOP_SERVICE_TOKEN")]
        service_token: Option<String>,
        /// The secret that the TLS terminator in front sends with the client certificate it verified. Without it no
        /// certificate passes
        #[arg(long, env = "SHOP_PROXY_SECRET")]
        proxy_secret: Option<String>,
        /// The address that serves the metrics on `/metrics`, one that only your own network reaches. Without it no
        /// metrics are served
        #[arg(long, env = "SHOP_METRICS_ADDR")]
        metrics_addr: Option<String>,
    },
    /// List the products
    List {
        /// At most this many products (1 to 100)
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

/// Runs the command of the command line `args`, the program name first, and writes what it shows to `out`.
///
/// A server serves until `shutdown` resolves: it then accepts no new connection and lets the open requests finish.
///
/// A wrong command line exits with its usage, as `clap` does.
///
/// # Errors
/// The server can't listen or a call fails.
pub async fn run(
    args: impl IntoIterator<Item = String>,
    out: &mut (impl Write + Send),
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let cli = Cli::parse_from(args);
    let token = cli.token;
    let client = connect(&cli.addr, token.as_deref().unwrap_or(crate::TOKEN))?;
    match cli.command {
        Command::Serve { service_token, proxy_secret, metrics_addr } => {
            let token = match token {
                Some(token) => token,
                None => {
                    // A token that nobody else knows: a server on the network never accepts the one of the examples.
                    let token = crate::public::random_token().map_err(|e| e.to_string())?;
                    writeln!(out, "token is '{token}'")?;
                    token
                }
            };
            let mut shop = Shop::default().with_token(token);
            if let Some(service_token) = service_token {
                shop = shop.with_service_token(service_token);
            }
            if let Some(secret) = proxy_secret {
                shop = shop.with_proxy_secret(secret);
            }
            // One JSON line per request, and the metrics of the requests on a listener of their own.
            let metrics = Metrics::default();
            tracing::subscriber::set_global_default(telemetry(metrics.clone()))?;
            let metrics_server = match metrics_addr {
                Some(addr) => Some(serve_metrics(&addr, metrics, out).await?),
                None => None,
            };
            serve(&cli.addr, router(Arc::new(shop)), out, shutdown).await?;
            if let Some(server) = metrics_server {
                server.abort();
            }
        }
        Command::List { limit } => {
            let products = list(&client, limit).await?;
            print(out, &products)?;
        }
        Command::Add { name, kind, sku, raw, seats } => {
            let product = match kind {
                Kind::Jar if seats.is_none() => {
                    let mut jar = types::JarRequest::new(name);
                    jar.raw = raw.then_some(true);
                    jar.sku = sku;
                    types::ProductRequest::Jar(jar)
                }
                Kind::Course if sku.is_none() && !raw => {
                    let mut course = types::CourseRequest::new(name);
                    course.seats = seats.into();
                    types::ProductRequest::Course(course)
                }
                Kind::Jar | Kind::Course => return Err("--sku and --raw describe a jar, --seats a course".into()),
            };
            let added = add(&client, product).await?;
            print(out, &added)?;
        }
        Command::Get { id } => match get(&client, id).await? {
            Some(product) => print(out, &product)?,
            None => return Err("no such product".into()),
        },
    }
    Ok(())
}

// ANCHOR: server
async fn serve(
    addr: &str,
    router: axum::Router,
    out: &mut impl Write,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let address = listener.local_addr()?;
    writeln!(out, "serving the honey shop on http://{address}")?;
    let service = router.into_make_service_with_connect_info::<std::net::SocketAddr>();
    axum::serve(listener, service).with_graceful_shutdown(shutdown).await
}

/// Both APIs of one shop, each under the path of its description.
///
/// An address makes at most 10 attempts a minute to sign in or to get a token.
fn router(shop: Arc<Shop>) -> axum::Router {
    let attempts = layers::attempt_limit(Arc::new(layers::Memory::default()), 10);
    let public_service = public::Server::new(Arc::clone(&shop)).operation_layer(attempts).into_service();
    let internal_service = api::Server::new(shop).into_service();
    axum::Router::new().nest_service("/api/v1", public_service).nest_service("/api/internal/v1", internal_service)
}
// ANCHOR_END: server

/// Serves `metrics` on `/metrics` at `addr` until the returned task is aborted.
async fn serve_metrics(
    addr: &str,
    metrics: Metrics,
    out: &mut impl Write,
) -> std::io::Result<tokio::task::JoinHandle<std::io::Result<()>>> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let address = listener.local_addr()?;
    writeln!(out, "serving the metrics on http://{address}/metrics")?;
    let router =
        axum::Router::new().route("/metrics", axum::routing::get(move || std::future::ready(metrics.render())));
    Ok(tokio::spawn(async move { axum::serve(listener, router).await }))
}

/// Prints one JSON line per request: every failed request, every request slower than 100 ms and one in ten others.
/// Counts every request in `metrics`.
fn telemetry(metrics: Metrics) -> impl tracing::Subscriber {
    use tracing_subscriber::layer::SubscriberExt as _;
    let wide_events = WideEvents::new(|line| println!("{line}"), Duration::from_millis(100), 10);
    tracing_subscriber::registry().with(wide_events).with(metrics)
}

// ANCHOR: client
/// Connects to the internal API at `addr` with the bearer token `token`.
fn connect(addr: &str, token: &str) -> Result<api::Client, api::ClientError> {
    let base_url = format!("http://{addr}/api/internal/v1");
    Ok(api::Client::new(base_url, ReqwestTransport::new())?.with_bearer(token))
}
// ANCHOR_END: client

/// Returns at most `limit` products.
async fn list(
    client: &api::Client,
    limit: Option<types::ListProductsLimit>,
) -> Result<Vec<types::Product>, api::ClientError> {
    let mut params = ops::list_products::Params::new();
    if let Some(limit) = limit {
        params = params.limit(limit);
    }
    Ok(client.list_products(params).await?.into_result()?.body)
}

/// Adds `product` to the catalog and returns it as the server stored it, with its ID.
async fn add(client: &api::Client, product: types::ProductRequest) -> Result<types::Product, api::ClientError> {
    Ok(client.create_product(product).await?.into_result()?)
}

/// Returns the product with this ID, `None` when there is none.
// ANCHOR: get
async fn get(client: &api::Client, id: i64) -> Result<Option<types::Product>, api::ClientError> {
    match client.get_product(id).await?.into_result() {
        Ok(product) => Ok(Some(product)),
        Err(ops::get_product::ErrorResponse::NotFound(_)) => Ok(None),
    }
}
// ANCHOR_END: get

/// Writes `value` as JSON.
fn print(out: &mut impl Write, value: &impl serde::Serialize) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(value)?;
    writeln!(out, "{json}")?;
    Ok(())
}
