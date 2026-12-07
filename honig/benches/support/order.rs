//! The order that the `unions` bench decodes.

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct Order {
    pub(crate) id: u64,
    pub(crate) customer: String,
    pub(crate) lines: Vec<Line>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct Line {
    pub(crate) sku: String,
    pub(crate) qty: u32,
    pub(crate) price: f64,
    pub(crate) note: String,
}
