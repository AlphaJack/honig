use crate::api::{self, operations as ops};

/// Serves the API at `addr` until Ctrl C, then lets the open requests finish.
pub async fn serve(addr: &str) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("serving on http://{addr}__base__");
    let service = api::Server::new(MyApi { db: Db }).into_service();
    let router = axum::Router::new().fallback_service(service);
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            tokio::signal::ctrl_c().await.ok();
        })
        .await
}

/// The state that the handlers share: each one reaches the database as `self.db`.
struct MyApi {
    db: Db,
}

struct Db;

impl api::Api for MyApi {
    /*items*/
}
