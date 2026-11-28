//! The server of the catalog and a client for it.
//!
//! 1. `cargo run -p shop -- serve` serves the catalog on `http://127.0.0.1:3000/v1`. It prints one wide event per
//!    request. The API key of the staff is `SHOP_API_KEY` or `--api-key`. Without one the server prints the key that it takes.
//! 2. In another terminal the other commands call it with the generated client:
//!    `cargo run -p shop -- add "Desk lamp" --kind physical --sku LMP-0001 --fragile`,
//!    `cargo run -p shop -- list --limit 10` and `cargo run -p shop -- get 0`.

use clap::{Parser, Subcommand};
use shop::Catalog;
use shop::api::{self, operations as ops, types};

/// The catalog of a shop: its server and a client for it.
#[derive(Parser)]
struct Cli {
    /// The address the server listens on and the client connects to
    #[arg(long, global = true, default_value = "127.0.0.1:3000")]
    addr: String,
    /// The API key of the staff: the server takes it and the client sends it
    #[arg(long, global = true, env = "SHOP_API_KEY")]
    api_key: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the catalog and print one wide event per request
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
        /// The stock keeping unit of a physical product, such as LMP-0001
        #[arg(long)]
        sku: Option<types::PhysicalSku>,
        /// A physical product that breaks easily
        #[arg(long)]
        fragile: bool,
        /// How many times a digital product may be downloaded
        #[arg(long)]
        downloads: Option<i32>,
    },
    /// Show the product with this ID
    Get { id: i64 },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Kind {
    Physical,
    Digital,
}

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let cli = Cli::parse();
    let key = cli.api_key;
    let shop = Shop::connect(&cli.addr, key.as_deref().unwrap_or(shop::API_KEY))?;
    match cli.command {
        Command::Serve => {
            let catalog = match key {
                Some(key) => Catalog::default().with_api_key(key),
                None => {
                    println!("API key is '{}'", shop::API_KEY);
                    Catalog::default()
                }
            };
            serve(&cli.addr, catalog).await?;
        }
        Command::List { limit } => print(&shop.list(limit).await?)?,
        Command::Add { name, kind, sku, fragile, downloads } => {
            let product = match kind {
                Kind::Physical if downloads.is_none() => {
                    let fragile = fragile.then_some(true);
                    types::ProductRequest::Physical(types::PhysicalRequest {
                        sku,
                        fragile,
                        ..types::PhysicalRequest::new(name)
                    })
                }
                Kind::Digital if sku.is_none() && !fragile => types::ProductRequest::Digital(types::DigitalRequest {
                    downloads: downloads.into(),
                    ..types::DigitalRequest::new(name)
                }),
                _ => return Err("--sku and --fragile describe a physical product, --downloads a digital one".into()),
            };
            print(&shop.add(product).await?)?;
        }
        Command::Get { id } => print(&shop.get(id).await?)?,
    }
    Ok(())
}

// ANCHOR: server
async fn serve(addr: &str, catalog: Catalog) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("serving the catalog on http://{addr}/v1");
    // One JSON line per request: the operation, the status, the duration, the body sizes and more.
    let app = api::Server::new(catalog).into_router().layer(axum::middleware::map_response(log));
    axum::serve(listener, app).await
}

/// Prints the wide event that the server put in the extensions of the response.
async fn log(resp: axum::response::Response) -> axum::response::Response {
    if let Some(event) = resp.extensions().get::<api::RequestEvent>() {
        println!("{}", event.to_json());
    }
    resp
}
// ANCHOR_END: server

// ANCHOR: shop
/// The catalog as the commands of this binary use it. It owns the generated client.
struct Shop<T> {
    client: api::Client<T>,
}
// ANCHOR_END: shop

type Failure = Box<dyn std::error::Error>;

impl Shop<honig::ReqwestTransport> {
    // ANCHOR: client
    /// Connects to the catalog at `addr` with the API key `key`.
    fn connect(addr: &str, key: &str) -> Result<Self, Failure> {
        let transport = honig::ReqwestTransport::new(format!("http://{addr}/v1"))?;
        Ok(Self { client: api::Client::new(transport).with_api_key(key) })
    }
    // ANCHOR_END: client
}

impl<T: api::Transport> Shop<T> {
    /// Returns at most `limit` products.
    async fn list(&self, limit: Option<types::ListProductsLimit>) -> Result<Vec<types::Product>, Failure> {
        let params = ops::list_products::Params { limit, ..ops::list_products::Params::new() };
        match self.client.list_products(params).await? {
            ops::list_products::Response::Ok { body, .. } => Ok(body),
            ops::list_products::Response::Default { status, body } => Err(answer(status.as_u16(), &body).into()),
        }
    }

    // ANCHOR: add
    /// Adds `product` to the catalog and returns it as the server stored it, with its ID.
    async fn add(&self, product: types::ProductRequest) -> Result<types::Product, Failure> {
        match self.client.create_product(ops::create_product::Params::new(product)).await? {
            ops::create_product::Response::Created(product) => Ok(product),
            ops::create_product::Response::Forbidden(error) => Err(error.message.into()),
            ops::create_product::Response::Default { status, body } => Err(answer(status.as_u16(), &body).into()),
        }
    }
    // ANCHOR_END: add

    // ANCHOR: get
    /// Returns the product with this ID.
    async fn get(&self, id: i64) -> Result<types::Product, Failure> {
        match self.client.get_product(ops::get_product::Params::new(id)).await? {
            ops::get_product::Response::Ok(product) => Ok(product),
            ops::get_product::Response::NotFound(error) => Err(error.message.into()),
        }
    }
    // ANCHOR_END: get
}

/// Prints `value` as JSON.
fn print(value: &impl serde::Serialize) -> Result<(), Failure> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// An error that the server answered with.
fn answer(status: u16, error: &types::Error) -> String {
    format!("{status}: {}", error.message)
}
