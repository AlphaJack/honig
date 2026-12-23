//! Hand-written checks for the `coverage` fixture.

#[path = "v32_coverage/limits.rs"]
mod limits;
use crate::support;
use crate::wide_events;

use honig::__private::Requirement;
use honig::__private::check_auth;
use honig::__private::json_decode;
use honig::__private::new_request;
use honig::__private::new_response;
use honig::__private::not_implemented;
use honig::__private::operation_path;
use honig::Body;
use honig::Granted;
use honig::Streamed;
use honig::http::HeaderName;
use honig::http::HeaderValue;
use honig::http::Request;
use honig::http::header;
use std::convert::Infallible;

use std::sync::Arc;
use std::sync::Mutex;
use subtle::ConstantTimeEq as _;

use e2e::v32_coverage::api::{self, operations as ops, types};
use honig::http::StatusCode;

use hyper::body::Frame;
use serde_json::json;

#[tokio::test]
#[expect(deprecated, reason = "`note` is deprecated in the description on purpose")]
async fn form_fields_follow_their_encoding_style() {
    let seen = Arc::new(Mutex::new(String::new()));
    let shared = Arc::clone(&seen);
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            let seen = Arc::clone(&shared);
            async move {
                // The own server of the operation and not the server of the API.
                assert_eq!(req.uri().to_string(), "https://forms.example.com/forms");
                if let Ok(mut s) = seen.lock() {
                    *s = String::from_utf8_lossy(req.body().bytes()).into_owned();
                }
                new_response(StatusCode::NO_CONTENT)
            }
        }),
    )
    .unwrap();
    let body = types::builders::SubmitFormBody {
        tags: vec!["a".to_owned(), "b".to_owned()],
        priority: types::SubmitFormBodyPriority::N2,
    }
    .filter(types::SubmitFormBodyFilter::new("x"))
    .note("a/b?c")
    .blob(vec![0xde, 0xad])
    .build();
    client.submit_form(body).await.unwrap_or_else(|e| panic!("{e}"));
    let wire = seen.lock().map_or_default(|s| s.clone());
    assert!(wire.contains("tags=a|b") || wire.contains("tags=a%7Cb"), "pipeDelimited: {wire}");
    assert!(wire.contains("filter%5Ba%5D=x") || wire.contains("filter[a]=x"), "deepObject: {wire}");
    assert!(wire.contains("note=a/b?c"), "allowReserved: {wire}");
    assert!(wire.contains("blob=3q0"), "format: byte is base64: {wire}");
    assert!(wire.contains("priority=2"), "integer enums travel as numbers: {wire}");
}

fn form(priority: types::SubmitFormBodyPriority) -> ops::submit_form::Params {
    let body = types::SubmitFormBody::new(vec!["a".to_owned()], priority);
    ops::submit_form::Params::new(body)
}

#[test]
fn integer_enum_values_are_checked() {
    assert_eq!(form(types::SubmitFormBodyPriority::N2).body.priority, types::SubmitFormBodyPriority::N2);
    assert_eq!(types::SubmitFormBodyPriority::try_from(2), Ok(types::SubmitFormBodyPriority::N2));
    assert_eq!(
        types::SubmitFormBodyPriority::try_from(7).map_err(|e| e.to_string()),
        Err("is not one of `1`, `2`, `3`".to_owned())
    );
    assert!(serde_json::from_str::<types::SubmitFormBodyPriority>("7").is_err());
}

/// Of several path servers the caller picks one: a reorder in the description changes no request.
#[test]
fn path_servers_expand_their_variables() {
    let path = |s: ops::put_blob::Server| operation_path(&[s.url()], "/blobs/1".to_owned()).0;
    assert_eq!(path(ops::put_blob::Server::Regional), "https://eu.blobs.example.com/blobs/1");
    assert_eq!(path(ops::put_blob::Server::Archive), "https://archive.blobs.example.com/blobs/1");
    assert_eq!(honig::__private::split_target("https://eu.blobs.example.com/blobs/1?x=1"), ("/blobs/1", "x=1"));
}

/// The servers of the API with their variables at a chosen value or their default.
#[test]
fn api_servers_expand_their_variables() {
    let [eu] = ops::SERVERS else { panic!("one server") };
    assert_eq!(eu.resolve(&[]).as_deref(), Ok("https://eu.example.com/v1"));
    assert_eq!(eu.resolve(&[("region", "us")]).as_deref(), Ok("https://us.example.com/v1"));
    assert!(eu.resolve(&[("region", "mars")]).is_err(), "not an allowed value");
}

/// The `createProduct` request a server received: the callback URLs use its body and its query.
fn received() -> api::Request {
    let mut req =
        new_request("POST", "/products".to_owned(), vec!["url=https%3A%2F%2Fhooks.example.com%2Fshared".to_owned()])
            .unwrap();
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    *req.body_mut() =
        Body::from(br#"{"name":"Honey","kind":"jar","callbackUrl":"https://hooks.example.com/sold"}"#.to_vec());
    req
}

#[test]
fn callback_urls_evaluate_their_expressions_against_the_request() {
    let req = received();
    let product: types::ProductRequest = serde_json::from_slice(req.body().bytes()).unwrap_or_else(|e| panic!("{e}"));
    let params = ops::create_product::Params::new(ops::create_product::Body::Json(product));
    let mut exchange = api::Exchange::default();
    exchange.request = Some(&req);
    assert_eq!(
        ops::create_product::callbacks::on_sold_url(&params, &exchange).as_deref(),
        Some("https://hooks.example.com/sold"),
        "`{{$request.body#/callbackUrl}}`"
    );
    assert_eq!(
        ops::create_product::callbacks::shared_url(&params, &exchange).as_deref(),
        Some("https://hooks.example.com/shared"),
        "`{{$request.query.url}}`, from `components/callbacks`"
    );
    let bare = api::Exchange::default();
    assert_eq!(ops::create_product::callbacks::on_sold_url(&params, &bare), None, "no request, no URL");
}

#[test]
fn a_closed_enum_refuses_unknown_values_and_writes_every_value_back() {
    let kind = types::ProductKind::Candle;
    assert_eq!(serde_json::from_str::<types::ProductKind>("\"candle\"").ok(), Some(kind));
    assert_eq!(serde_json::to_string(&kind).ok(), Some("\"candle\"".to_owned()));
    assert_eq!(kind.to_string(), "candle");
    assert_eq!("candle".parse::<types::ProductKind>(), Ok(kind));
    let err = serde_json::from_str::<types::ProductKind>("\"soap\"").expect_err("not listed");
    assert!(err.to_string().starts_with("is not one of `"), "{err}");
    assert!(types::ProductKind::try_from("soap").is_err());
}

#[test]
fn a_pattern_newtype_reads_back_the_text_it_was_built_from() {
    let name = types::ProductName::try_from("Acacia Honey").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(name.as_str(), "Acacia Honey");
    assert_eq!(AsRef::<str>::as_ref(&name), "Acacia Honey");
    assert_eq!(name.to_string(), "Acacia Honey");
    assert_eq!(name.into_inner(), "Acacia Honey");
    assert!(types::ProductName::try_from("Honey1").is_err(), "breaks `^[A-Za-z ]+$`");
}

#[test]
fn each_scheme_hands_the_operation_its_typed_credential() {
    use api::server::{Credential, credentials};
    use honig::__private::{KeyIn, Scheme};
    /// A scheme, the header that satisfies it and the credential that the operation sees.
    type Case = (Scheme, Option<(&'static str, &'static str)>, Credential<'static>);
    let cases: [Case; 7] = [
        (Scheme::Bearer("bearer"), Some(("Authorization", "Bearer jwt")), Credential::Bearer("jwt")),
        (
            Scheme::Basic("basic"),
            Some(("Authorization", "Basic dTpwOnc=")),
            Credential::Basic { user: "u", password: "p:w" },
        ),
        (Scheme::Basic("basic"), Some(("Authorization", "Basic dQ==")), Credential::Basic { user: "u", password: "" }),
        (Scheme::ApiKey("api_key", KeyIn::Header, "X-Key"), Some(("X-Key", "k1")), Credential::ApiKey("k1")),
        (Scheme::MutualTls("mtls"), None, Credential::Mtls),
        (Scheme::Bearer("oidc"), Some(("Authorization", "Bearer id")), Credential::Oidc("id")),
        (Scheme::Bearer("oauth2"), Some(("Authorization", "Bearer at")), Credential::Oauth2("at")),
    ];
    for (scheme, header, want) in cases {
        let mut req = new_request("GET", "/products".to_owned(), vec![]).unwrap();
        if let Some((name, value)) = header {
            req.headers_mut()
                .append(HeaderName::try_from(name).unwrap(), HeaderValue::try_from(value.to_owned()).unwrap());
        }
        let requirements: &[&[Requirement]] = &[&[(scheme, &[])]];
        let satisfied = check_auth(req.headers(), "", requirements).unwrap_or_else(|| panic!("{scheme:?} satisfied"));
        let ctx = api::Context::new(req, ops::Operation::ListProducts, satisfied);
        assert_eq!(credentials(&ctx), [want], "{scheme:?}");
    }
}

/// Keeps the last parameters that it decoded. A client to server round trip compares them with the ones that the client
/// sent, also where the answer has no body.
#[derive(Default)]
struct Products {
    seen: Mutex<Option<Box<dyn std::any::Any + Send>>>,
}

impl Products {
    fn keep<P: Clone + Send + 'static>(&self, p: &P) {
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(Box::new(p.clone()));
        }
    }

    /// The parameters that the server decoded last if they are a `P`.
    fn last<P: Clone + 'static>(&self) -> Option<P> {
        self.seen.lock().ok()?.as_ref()?.downcast_ref::<P>().cloned()
    }
}

fn honey() -> types::Product {
    lamp_numbered(7).unwrap_or_else(|e| panic!("{e}"))
}

/// The honey with the id `id`. Its schema is checked whole (`types::Product` wraps `types::ProductProperties`).
fn lamp_numbered(id: i64) -> Result<types::Product, api::BuildError> {
    // ANCHOR: whole-schema
    let honey = types::builders::Product { id, name: "Honey", kind: types::ProductKind::Jar }.build()?;
    let fields: &types::ProductProperties = honey.as_ref();
    // ANCHOR_END: whole-schema
    assert_eq!(fields.name.as_str(), "Honey");
    Ok(honey)
}

impl api::Api for Products {
    type Bearer = ();
    type ApiKey = String;
    type Oauth2 = String;

    fn error_response(rejection: api::RejectedRequest) -> api::Response {
        rejection.response()
    }

    async fn verify_bearer(&self, token: &str, _: &api::Request) -> Result<Option<()>, api::ApiError> {
        Ok((!bool::from(token.as_bytes().ct_eq(REFUSED_BEARER.as_bytes()))).then_some(()))
    }
    async fn verify_api_key(&self, key: &str, _: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(Some(key.to_owned()))
    }
    async fn verify_oauth2(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<Granted<String, ops::Oauth2Scope>>, api::ApiError> {
        Ok(Some(Granted::new(token.to_owned(), vec![ops::Oauth2Scope::Read, ops::Oauth2Scope::Write])))
    }

    async fn submit_form(
        &self,
        req: ops::submit_form::Request<Self>,
    ) -> Result<ops::submit_form::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::submit_form::Response::NoContent)
    }

    async fn get_blob(&self, req: ops::get_blob::Request<Self>) -> Result<ops::get_blob::Response, api::ApiError> {
        // The blob of an id is its bytes, and its version their count.
        let bytes = req.params.id.into_bytes();
        let etag = format!("\"{}\"", bytes.len());
        Ok(ops::get_blob::Response::Ok { body: bytes.into(), etag: Some(etag) })
    }

    async fn put_blob(&self, req: ops::put_blob::Request<Self>) -> Result<ops::put_blob::Response, api::ApiError> {
        let bytes = req.params.body.collect().await?;
        let size = i64::try_from(bytes.len()).ok();
        Ok(ops::put_blob::Response::Ok { body: bytes.into(), x_size: size, x_quota: types::PutBlobOkXQuota::new(10) })
    }

    async fn append_blob(
        &self,
        req: ops::append_blob::Request<Self>,
    ) -> Result<ops::append_blob::Response, api::ApiError> {
        let bytes = match req.params.body {
            Some(ops::append_blob::Body::OctetStream(blob)) => {
                self.keep(&blob.is_streamed());
                Some(blob.collect().await?.len())
            }
            Some(ops::append_blob::Body::Json(text)) => Some(text.len()),
            None => None,
        };
        let mut ok = types::AppendBlobOk::new();
        ok.bytes = bytes.and_then(|n| i64::try_from(n).ok());
        Ok(ops::append_blob::Response::Ok(ok))
    }

    async fn list_products(
        &self,
        req: ops::list_products::Request<Self>,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        self.keep(&req.params);
        let body = match req.params.media_type {
            ops::list_products::MediaType::Json => ops::list_products::OkBody::Json(vec![honey()]),
            ops::list_products::MediaType::Jsonl => ops::list_products::OkBody::Jsonl(vec![honey()].into()),
        };
        Ok(ops::list_products::Response::Ok { body, x_next: Some("next".to_owned()), x_total: Some(1) })
    }

    async fn create_product(
        &self,
        req: ops::create_product::Request<Self>,
    ) -> Result<ops::create_product::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::create_product::Response::Created)
    }

    async fn search_products(
        &self,
        req: ops::search_products::Request<Self>,
    ) -> Result<ops::search_products::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::search_products::Response::Ok(vec![honey()]))
    }

    async fn copy_products(
        &self,
        req: ops::copy_products::Request<Self>,
    ) -> Result<ops::copy_products::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::copy_products::Response::NoContent)
    }

    async fn get_products_search(
        &self,
        req: ops::get_products_search::Request<Self>,
    ) -> Result<ops::get_products_search::Response, api::ApiError> {
        let found = types::builders::ProductSearch {
            lang: req.params.lang,
            brand: req.params.brand,
            sku: req.params.sku.as_str(),
            category: req.params.category.as_str(),
            limit: req.params.limit,
        }
        .build();
        Ok(ops::get_products_search::Response::Ok(found))
    }

    async fn list_beta_orders(
        &self,
        req: ops::list_beta_orders::Request<Self>,
    ) -> Result<ops::list_beta_orders::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::list_beta_orders::Response::NoContent)
    }

    async fn lookup_orders(
        &self,
        req: ops::lookup_orders::Request<Self>,
    ) -> Result<ops::lookup_orders::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::lookup_orders::Response::NoContent)
    }

    async fn select_orders(
        &self,
        req: ops::select_orders::Request<Self>,
    ) -> Result<ops::select_orders::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::select_orders::Response::NoContent)
    }

    async fn filter_orders(
        &self,
        req: ops::filter_orders::Request<Self>,
    ) -> Result<ops::filter_orders::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::filter_orders::Response::NoContent)
    }

    async fn get_product(
        &self,
        req: ops::get_product::Request<Self>,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        self.keep(&req.params);
        let product = lamp_numbered(req.params.product_id).map_err(|e| {
            api::ApiError::new(StatusCode::BAD_REQUEST, &types::builders::Error {}.message(e.to_string()).build())
        })?;
        Ok(ops::get_product::Response::Ok(product))
    }

    async fn put_product(
        &self,
        req: ops::put_product::Request<Self>,
    ) -> Result<ops::put_product::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::put_product::Response::Ok(types::PutProductOk::new()))
    }

    async fn delete_product(
        &self,
        req: ops::delete_product::Request<Self>,
    ) -> Result<ops::delete_product::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::delete_product::Response::NoContent)
    }

    async fn options_product(
        &self,
        req: ops::options_product::Request<Self>,
    ) -> Result<ops::options_product::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::options_product::Response::Ok)
    }

    async fn head_product(
        &self,
        req: ops::head_product::Request<Self>,
    ) -> Result<ops::head_product::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::head_product::Response::Ok)
    }

    async fn patch_product(
        &self,
        req: ops::patch_product::Request<Self>,
    ) -> Result<ops::patch_product::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::patch_product::Response::Ok)
    }

    async fn trace_product(
        &self,
        req: ops::trace_product::Request<Self>,
    ) -> Result<ops::trace_product::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::trace_product::Response::Ok)
    }

    async fn search(&self, req: ops::search::Request<Self>) -> Result<ops::search::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::search::Response::Ok(vec![types::SearchOkItem::new(types::SearchOkItemData(honey()))].into()))
    }

    async fn search_jars(
        &self,
        req: ops::search_jars::Request<Self>,
    ) -> Result<ops::search_jars::Response, api::ApiError> {
        let ops::search_jars::Params { organic, raw, local, sealed } = req.params;
        let flags = [("organic", organic), ("raw", raw), ("local", local), ("sealed", sealed)];
        let found = flags.map(|(name, on)| (name.to_owned(), [(on.to_string(), vec![i64::from(on)])].into()));
        Ok(ops::search_jars::Response::Ok(found.into()))
    }

    async fn stream_product_links(
        &self,
        req: ops::stream_product_links::Request<Self>,
    ) -> Result<ops::stream_product_links::Response, api::ApiError> {
        let url = format!("https://shop.example.com/{}/acacia", req.params.category);
        let link = api::url::Url::parse(&url)?;
        Ok(ops::stream_product_links::Response::Ok(vec![link].into()))
    }

    async fn create_receipt(
        &self,
        req: ops::create_receipt::Request<Self>,
    ) -> Result<ops::create_receipt::Response, api::ApiError> {
        let receipt = types::Receipt::new(format!("R{}-1", req.params.register));
        Ok(ops::create_receipt::Response::Created(receipt))
    }

    async fn create_receipt_draft(
        &self,
        req: ops::create_receipt_draft::Request<Self>,
    ) -> Result<ops::create_receipt_draft::Response, api::ApiError> {
        let fields = req.params.body.map_or_default(|d| d.additional_properties);
        let mut draft = types::ReceiptDraft::new("D-1");
        draft.additional_properties = fields;
        Ok(ops::create_receipt_draft::Response::Created(draft))
    }

    async fn replace_locker(
        &self,
        req: ops::replace_locker::Request<Self>,
    ) -> Result<ops::replace_locker::Response, api::ApiError> {
        Ok(ops::replace_locker::Response::Ok(types::Locker::from_request(req.params.body)))
    }

    async fn get_order_notes(
        &self,
        req: ops::get_order_notes::Request<Self>,
    ) -> Result<ops::get_order_notes::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::get_order_notes::Response::NoContent)
    }

    async fn add_order_note(
        &self,
        req: ops::add_order_note::Request<Self>,
    ) -> Result<ops::add_order_note::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::add_order_note::Response::NoContent)
    }

    async fn get_shelf_plan(
        &self,
        req: ops::get_shelf_plan::Request<Self>,
    ) -> Result<ops::get_shelf_plan::Response, api::ApiError> {
        Ok(ops::get_shelf_plan::Response::Ok(Box::new(shelf_plan(&format!("plan {}", req.params.id)))))
    }
    async fn get_return(
        &self,
        req: ops::get_return::Request<Self>,
    ) -> Result<ops::get_return::Response, api::ApiError> {
        Ok(ops::get_return::Response::NotFound(format!("return {}", req.params.id)))
    }

    async fn report_damage(
        &self,
        req: ops::report_damage::Request<Self>,
    ) -> Result<ops::report_damage::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::report_damage::Response::NoContent)
    }

    async fn replace_order_lines(
        &self,
        req: ops::replace_order_lines::Request<Self>,
    ) -> Result<ops::replace_order_lines::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::replace_order_lines::Response::NoContent)
    }

    async fn amend_order_lines(
        &self,
        req: ops::amend_order_lines::Request<Self>,
    ) -> Result<ops::amend_order_lines::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::amend_order_lines::Response::NoContent)
    }

    async fn get_order_status(
        &self,
        req: ops::get_order_status::Request<Self>,
    ) -> Result<ops::get_order_status::Response, api::ApiError> {
        let x_channel = if req.params.order_id < WEB_ORDERS { types::Channel::Store } else { types::Channel::Web };
        Ok(ops::get_order_status::Response::NoContent { x_channel })
    }

    async fn get_order_history(
        &self,
        req: ops::get_order_history::Request<Self>,
    ) -> Result<ops::get_order_history::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::get_order_history::Response::NoContent)
    }

    async fn get_order_summary(
        &self,
        req: ops::get_order_summary::Request<Self>,
    ) -> Result<ops::get_order_summary::Response, api::ApiError> {
        let summary = types::builders::GetOrderSummaryOk {}.label(req.params.order_id.to_string()).build();
        Ok(ops::get_order_summary::Response::Ok(summary))
    }

    async fn get_order_invoice(
        &self,
        req: ops::get_order_invoice::Request<Self>,
    ) -> Result<ops::get_order_invoice::Response, api::ApiError> {
        let invoice = types::GetOrderInvoiceOk::new(req.params.order_id);
        Ok(ops::get_order_invoice::Response::Ok(ops::get_order_invoice::OkBody::Json(invoice)))
    }

    async fn copy_order(
        &self,
        req: ops::copy_order::Request<Self>,
    ) -> Result<ops::copy_order::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::copy_order::Response::NoContent)
    }

    async fn get_reservation_cancellation(
        &self,
        req: ops::get_reservation_cancellation::Request<Self>,
    ) -> Result<ops::get_reservation_cancellation::Response, api::ApiError> {
        let summary = types::builders::WarehouseInventoryReservationCancellationConfirmationSummary {}
            .reservation(req.params.id)
            .build();
        Ok(ops::get_reservation_cancellation::Response::Ok(summary))
    }

    async fn export_orders(
        &self,
        req: ops::export_orders::Request<Self>,
    ) -> Result<ops::export_orders::Response, api::ApiError> {
        let since = lamp_numbered(req.params.since)?;
        let status = ops::export_orders::SuccessfulStatus::OK;
        Ok(ops::export_orders::Response::Successful { status, body: vec![since].into() })
    }

    async fn create_tasting(
        &self,
        req: ops::create_tasting::Request<Self>,
    ) -> Result<ops::create_tasting::Response, api::ApiError> {
        let judges = req.params.body.and_then(|b| b.judges).unwrap_or_default();
        let signed = judges.into_keys().map(|judge| (judge, types::builders::TastingJudgesValue {}.build()));
        let tasting = types::builders::Tasting {}.judges(signed.collect::<std::collections::BTreeMap<_, _>>()).build();
        Ok(ops::create_tasting::Response::Created(tasting))
    }

    async fn from_template(
        &self,
        req: ops::from_template::Request<Self>,
    ) -> Result<ops::from_template::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::from_template::Response::NoContent)
    }

    async fn iter(&self, req: ops::iter::Request<Self>) -> Result<ops::iter::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::iter::Response::NoContent)
    }

    async fn move_(&self, req: ops::move_::Request<Self>) -> Result<ops::move_::Response, api::ApiError> {
        let label = format!("jar {}", req.params.id).into_bytes();
        Ok(ops::move_::Response::Ok(label.into()))
    }

    async fn new2(&self, req: ops::new2::Request<Self>) -> Result<ops::new2::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::new2::Response::NoContent)
    }

    async fn dispatch3(&self, req: ops::dispatch3::Request<Self>) -> Result<ops::dispatch3::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::dispatch3::Response::NoContent)
    }

    async fn move_stream2(
        &self,
        req: ops::move_stream2::Request<Self>,
    ) -> Result<ops::move_stream2::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::move_stream2::Response::NoContent)
    }

    async fn match_(&self, req: ops::match_::Request<Self>) -> Result<ops::match_::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::match_::Response::Ok(types::Listing::new()))
    }

    async fn get_stock(&self, req: ops::get_stock::Request<Self>) -> Result<ops::get_stock::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::get_stock::Response::Ok(types::builders::Stock {}.jars(4).build()))
    }

    async fn print_label(
        &self,
        req: ops::print_label::Request<Self>,
    ) -> Result<ops::print_label::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::print_label::Response::Ok("Acacia".to_owned()))
    }

    async fn save_card_options(
        &self,
        req: ops::save_card_options::Request<Self>,
    ) -> Result<ops::save_card_options::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::save_card_options::Response::NoContent)
    }

    async fn set_card_limit(
        &self,
        req: ops::set_card_limit::Request<Self>,
    ) -> Result<ops::set_card_limit::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::set_card_limit::Response::NoContent)
    }

    async fn get_invoice(
        &self,
        req: ops::get_invoice::Request<Self>,
    ) -> Result<ops::get_invoice::Response, api::ApiError> {
        Ok(ops::get_invoice::Response::Ok(format!("invoice {}", req.params.id)))
    }

    async fn open_till(&self, req: ops::open_till::Request<Self>) -> Result<ops::open_till::Response, api::ApiError> {
        Ok(ops::open_till::Response::Ok(vec![req.security, req.params.x_key.unwrap_or_default()]))
    }

    async fn get_main_scale(
        &self,
        _: ops::get_main_scale::Request<Self>,
    ) -> Result<ops::get_main_scale::Response, api::ApiError> {
        Ok(ops::get_main_scale::Response::Ok(types::builders::Scale {}.spare("B2").build()?))
    }

    async fn get_scale(&self, req: ops::get_scale::Request<Self>) -> Result<ops::get_scale::Response, api::ApiError> {
        Ok(ops::get_scale::Response::Ok(ops::responses::Scale::Plain(req.params.id)))
    }

    async fn get_report(
        &self,
        req: ops::get_report::Request<Self>,
    ) -> Result<ops::get_report::Response, api::ApiError> {
        let id = req.params.id;
        let body = match req.params.media_type {
            ops::get_report::MediaType::Json => {
                ops::get_report::OkBody::Json(types::SalesReport::new(format!("store {id}")))
            }
            ops::get_report::MediaType::HalJson => ops::get_report::OkBody::HalJson(
                types::builders::GetReportOk {}.self_link(format!("/reports/{id}")).build(),
            ),
        };
        Ok(ops::get_report::Response::Ok(body))
    }

    async fn get_catalog(
        &self,
        req: ops::get_catalog::Request<Self>,
    ) -> Result<ops::get_catalog::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::get_catalog::Response::NoContent)
    }

    async fn get_catalog_params(
        &self,
        req: ops::get_catalog_params::Request<Self>,
    ) -> Result<ops::get_catalog_params::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::get_catalog_params::Response::NoContent)
    }

    async fn add_note(&self, req: ops::add_note::Request<Self>) -> Result<ops::add_note::Response, api::ApiError> {
        Ok(ops::add_note::Response::created(req.params.body, Some(1), None))
    }

    async fn find_box(&self, req: ops::find_box::Request<Self>) -> Result<ops::find_box::Response, api::ApiError> {
        let ops::find_box::Params { width, height, depth, weight, color, shelf, row, bin } = req.params;
        let found = types::builders::Box_ { width, height, depth, weight, color, shelf, row, bin }.build();
        Ok(ops::find_box::Response::Ok(found))
    }

    async fn ping(&self, req: ops::ping::Request<Self>) -> Result<ops::ping::Response, api::ApiError> {
        self.keep(&req.security);
        Err(not_implemented())
    }

    async fn archive(&self, req: ops::archive::Request<Self>) -> Result<ops::archive::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::archive::Response::NoContent)
    }

    async fn unarchive(&self, req: ops::unarchive::Request<Self>) -> Result<ops::unarchive::Response, api::ApiError> {
        self.keep(&req.params);
        Ok(ops::unarchive::Response::NoContent)
    }
}

/// Each answer carries what its request sent: a path, a query, a body or the media type that the client accepts.
#[tokio::test]
async fn each_operation_answers_from_its_request() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    let receipt = client.create_receipt(ops::create_receipt::builders::Params { register: 3 }).await;
    assert_eq!(receipt.ok(), Some(ops::create_receipt::Response::Created(types::Receipt::new("R3-1"))));
    let locker = types::builders::LockerRequest {}.pin("4711").alarm(true).shelves(3).build();
    let replaced = types::builders::Locker {}.alarm(true).shelves(3).build();
    let answer = client.replace_locker(locker).await;
    assert_eq!(answer.ok(), Some(ops::replace_locker::Response::Ok(replaced)));
    let summary = client.get_order_summary(ops::get_order_summary::builders::Params { order_id: 7 }).await;
    let label = types::builders::GetOrderSummaryOk {}.label("7").build();
    assert_eq!(summary.ok(), Some(ops::get_order_summary::Response::Ok(label)));
    for (order_id, channel) in [(5, types::Channel::Store), (WEB_ORDERS, types::Channel::Web)] {
        let status = client.get_order_status(order_id).await;
        assert_eq!(status.ok(), Some(ops::get_order_status::Response::NoContent { x_channel: channel }));
    }
    let copy = ops::copy_order::builders::Params { order_id: 9 }.build();
    let copied = client.copy_order(&copy).await;
    assert_eq!(copied.ok(), Some(ops::copy_order::Response::NoContent));
    assert_eq!(products.last(), Some(copy));
    let report = client.get_report(5).await.map(ops::get_report::Response::into_result);
    let Ok(Ok(body)) = report else { panic!("the report: {report:?}") };
    assert_eq!(body, ops::get_report::OkBody::Json(types::SalesReport::new("store 5")));
    assert_eq!(client.from_template(6).await.ok(), Some(ops::from_template::Response::NoContent));
    assert_eq!(products.last(), Some(ops::from_template::Params::new(6)));
    assert_eq!(client.iter(6).await.ok(), Some(ops::iter::Response::NoContent));
    assert_eq!(products.last(), Some(ops::iter::Params::new(6)));
    let invoice = client.get_invoice(8).await;
    assert_eq!(invoice.ok(), Some(ops::get_invoice::Response::Ok("invoice 8".to_owned())));
    let label = client.move_("A1".to_owned()).await;
    let Ok(ops::move_::Response::Ok(label)) = label else { panic!("the label: {label:?}") };
    assert_eq!(label.collect().await.ok(), Some(b"jar A1".to_vec()));
}

/// A parameter called like a field of `Params` that the description does not declare arrives beside that field.
#[tokio::test]
async fn a_parameter_called_like_a_field_of_params_gets_a_number() {
    let products = Arc::new(Products::default());
    let body = types::builders::PrintLabelBody { logo: vec![0xFF, 0xD8] }.build();
    let sent = ops::print_label::Params::new(body)
        .media_type(ops::print_label::MediaType::Plain)
        .media_type2("matte paper")
        .part_types2("logo");
    let label = served(&products).print_label(sent.clone()).await;
    assert_eq!(label.ok(), Some(ops::print_label::Response::Ok("Acacia".to_owned())));
    assert_eq!(products.last(), Some(sent));
}

/// Returns a plan whose slots each have the label `label`.
fn shelf_plan(label: &str) -> types::ShelfPlan {
    let slot = |shelf: usize, at: usize| types::builders::ShelfSlot { sku: format!("{shelf}-{at}"), label }.build();
    types::ShelfPlan::new(std::array::from_fn::<_, 32, _>(|shelf| {
        std::array::from_fn::<_, 30, _>(|at| slot(shelf, at))
    }))
}

/// A union boxes each of its objects, large or small, and stores a union in place.
#[test]
fn a_union_boxes_each_of_its_objects() {
    let pointer = size_of::<Box<types::ShelfPlan>>();
    assert!(size_of::<types::ShelfPlanLink>() <= size_of::<String>() + pointer);
    assert!(size_of::<types::ReturnSlip>() <= size_of::<types::ReturnPoint>() + pointer);
    assert!(size_of::<types::ReturnCourier>() <= size_of::<types::ReturnNote>() + pointer);
    let slot = types::builders::ShelfSlot { sku: "1-1", label: "Acacia" }.build();
    let boxed: Box<types::ShelfSlot> = match slot.clone().into() {
        types::ShelfPlanLink::ShelfSlot(boxed) => boxed,
        other @ (types::ShelfPlanLink::ShelfPlan(_) | types::ShelfPlanLink::String(_)) => panic!("{other:?}"),
    };
    assert_eq!(*boxed, slot);
}

/// A response boxes a body only when it is so large that a copy of it on the stack matters. `report_damage` and
/// `get_return` store theirs in place.
#[tokio::test]
async fn a_response_boxes_only_a_very_large_body() {
    assert!(size_of::<ops::get_shelf_plan::Response>() < size_of::<types::ShelfPlan>() / 100);
    assert!(size_of::<ops::get_return::ErrorResponse>() >= size_of::<types::ReturnAddress>());
    assert!(size_of::<ops::report_damage::Body>() >= size_of::<types::ReportDamageBody>());
    let products = Arc::new(Products::default());
    let plan = served(&products).get_shelf_plan(ops::get_shelf_plan::Params::new(7)).await;
    assert_eq!(plan.ok(), Some(ops::get_shelf_plan::Response::Ok(Box::new(shelf_plan("plan 7")))));
    let sent = ops::report_damage::Params::new(ops::report_damage::Body::Plain("A dent".to_owned()));
    let got = served(&products).report_damage(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::report_damage::Response::NoContent));
    let missing = served(&products).get_return(ops::get_return::Params::new(7)).await;
    assert_eq!(missing.ok(), Some(ops::get_return::Response::NotFound("return 7".to_owned())));
    assert_eq!(products.last(), Some(sent));
}

/// The operations on an order whose answer has no body decode what the client sent.
#[tokio::test]
async fn each_operation_on_an_order_decodes_its_request() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    let line: types::ProductRequest =
        serde_json::from_value(json!({"name": "Honey", "kind": "jar"})).unwrap_or_else(|e| panic!("{e}"));

    let sent = ops::get_order_notes::builders::Params { order_id: 1 }.build();
    let got = client.get_order_notes(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::get_order_notes::Response::NoContent));
    assert_eq!(products.last(), Some(sent));

    let sent =
        ops::add_order_note::builders::Params { order_id: 2, channel: types::Channel::Web, body: "Ring twice" }.build();
    let got = client.add_order_note(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::add_order_note::Response::NoContent));
    assert_eq!(products.last(), Some(sent));

    let sent = ops::replace_order_lines::Params::new(3, line.clone());
    let got = client.replace_order_lines(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::replace_order_lines::Response::NoContent));
    assert_eq!(products.last(), Some(sent));

    for sent in [ops::amend_order_lines::Params::new(4), ops::amend_order_lines::Params::new(4).body(line)] {
        let got = client.amend_order_lines(sent.clone()).await;
        assert_eq!(got.ok(), Some(ops::amend_order_lines::Response::NoContent), "{sent:?}");
        assert_eq!(products.last(), Some(sent));
    }

    let sent = ops::get_order_history::builders::Params { order_id: 5, channel: types::Channel::Store }.build();
    let got = client.get_order_history(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::get_order_history::Response::NoContent));
    assert_eq!(products.last(), Some(sent));
}

/// The operations on the stock, the catalog and the archive decode what the client sent.
#[tokio::test]
async fn each_operation_on_the_stock_decodes_its_request() {
    let products = Arc::new(Products::default());
    let client = served(&products);

    let sent = ops::match_::builders::Params { id: "A1" }.build();
    let got = client.match_(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::match_::Response::Ok(types::Listing::new())));
    assert_eq!(products.last(), Some(sent));

    let sent = ops::get_stock::builders::Params { sku: "HONEY" }.build();
    let got = client.get_stock(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::get_stock::Response::Ok(types::builders::Stock {}.jars(4).build())));
    assert_eq!(products.last(), Some(sent));

    for sent in [ops::get_catalog::Params::new(), ops::get_catalog::Params::new().q("raw honey").rating(3.5)] {
        let got = client.get_catalog(sent.clone()).await;
        assert_eq!(got.ok(), Some(ops::get_catalog::Response::NoContent), "{sent:?}");
        assert_eq!(products.last(), Some(sent));
    }

    let sent = ops::get_catalog_params::Params::new().q("raw honey");
    let got = client.get_catalog_params(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::get_catalog_params::Response::NoContent));
    assert_eq!(products.last(), Some(sent));

    let sent = ops::archive::builders::Params { sku: "HONEY" }.build();
    assert_eq!(client.archive(sent.clone()).await.ok(), Some(ops::archive::Response::NoContent));
    assert_eq!(products.last(), Some(sent));

    let sent = ops::unarchive::builders::Params { sku: "JAM" }.build();
    assert_eq!(client.unarchive(sent.clone()).await.ok(), Some(ops::unarchive::Response::NoContent));
    assert_eq!(products.last(), Some(sent));
}

/// An operation called like a method of the client or a function of the server gets a number and is served.
#[tokio::test]
async fn an_operation_called_like_an_own_method_is_served() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    assert_eq!(client.new2(1).await.ok(), Some(ops::new2::Response::NoContent));
    assert_eq!(products.last(), Some(ops::new2::Params::new(1)));
    assert_eq!(client.dispatch3(2).await.ok(), Some(ops::dispatch3::Response::NoContent));
    assert_eq!(products.last(), Some(ops::dispatch3::Params::new(2)));
    assert_eq!(client.move_stream2(3).await.ok(), Some(ops::move_stream2::Response::NoContent));
    assert_eq!(products.last(), Some(ops::move_stream2::Params::new(3)));
}

/// The first order placed on the web: the orders before it were placed in a store.
const WEB_ORDERS: i64 = 1000;

/// A token that `bearer` refuses and `oauth2` accepts.
const REFUSED_BEARER: &str = "oauth2 only";

/// The description lists `oauth2` before `api_key` in its third alternative. Its variant has a field per scheme in
/// name order, and each field gets the value of its own scheme.
#[tokio::test]
#[expect(deprecated, reason = "`oauth2` is deprecated in the description on purpose")]
async fn an_alternative_of_two_schemes_passes_each_its_value() {
    let products = Arc::new(Products::default());
    let service = api::Server::new(Arc::clone(&products)).into_service();
    let client = api::Client::new("", service).unwrap().with_oauth2(REFUSED_BEARER).with_api_key("k1");
    let answer = client.ping().await;
    assert!(matches!(answer, Ok(ops::ping::Response::Default { .. })), "{answer:?}");
    let passed = products.last::<ops::ping::Security<Products>>();
    let Some(ops::ping::Security::ApiKeyAndOauth2 { api_key, oauth2 }) = passed else {
        panic!("the API key and the token: {passed:?}")
    };
    assert_eq!((api_key.as_str(), oauth2.as_str()), ("k1", REFUSED_BEARER));
}

/// A client whose requests reach `products` through the API server.
#[expect(deprecated, reason = "`oauth2` is deprecated in the description on purpose")]
fn served(products: &Arc<Products>) -> api::Client {
    let service = api::Server::new(Arc::clone(products)).into_service();
    api::Client::new("", service).unwrap().with_oauth2("t")
}

#[tokio::test]
#[expect(deprecated, reason = "`note` is deprecated in the description on purpose")]
async fn the_server_decodes_the_form_the_client_encodes() {
    let products = Arc::new(Products::default());
    let body = types::builders::SubmitFormBody {
        tags: vec!["a".to_owned(), "b".to_owned()],
        priority: types::SubmitFormBodyPriority::N3,
    }
    .filter(types::builders::SubmitFormBodyFilter { a: "x" }.b("y z").build())
    .note("a/b?c")
    .blob(vec![0xde, 0xad])
    .build();
    let sent = ops::submit_form::Params::new(body);
    let got = served(&products).submit_form(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::submit_form::Response::NoContent));
    assert_eq!(products.last(), Some(sent));
}

/// Every method of `/products/{productId}`, `COPY` and the path parameter reach their operation.
#[tokio::test]
async fn each_method_reaches_its_operation() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    assert_eq!(
        client.get_product(9).await.ok(),
        Some(ops::get_product::Response::Ok(lamp_numbered(9).unwrap_or_else(|e| panic!("{e}"))))
    );
    assert_eq!(products.last(), Some(ops::get_product::Params::new(9)));
    assert_eq!(client.put_product(9).await.ok(), Some(ops::put_product::Response::Ok(types::PutProductOk::new())));
    assert_eq!(products.last(), Some(ops::put_product::Params::new(9)));
    assert_eq!(client.delete_product(9).await.ok(), Some(ops::delete_product::Response::NoContent));
    assert_eq!(products.last(), Some(ops::delete_product::Params::new(9)));
    assert_eq!(client.options_product(9).await.ok(), Some(ops::options_product::Response::Ok));
    assert_eq!(products.last(), Some(ops::options_product::Params::new(9)));
    assert_eq!(client.head_product(9).await.ok(), Some(ops::head_product::Response::Ok));
    assert_eq!(products.last(), Some(ops::head_product::Params::new(9)));
    assert_eq!(client.patch_product(9).await.ok(), Some(ops::patch_product::Response::Ok));
    assert_eq!(products.last(), Some(ops::patch_product::Params::new(9)));
    assert_eq!(client.trace_product(9).await.ok(), Some(ops::trace_product::Response::Ok));
    assert_eq!(products.last(), Some(ops::trace_product::Params::new(9)));
    let copy = ops::copy_products::Params::new().x_trace("01234567-89ab-4def-8123-456789abcdef".parse().unwrap());
    assert_eq!(client.copy_products(copy.clone()).await.ok(), Some(ops::copy_products::Response::NoContent));
    assert_eq!(products.last(), Some(copy));
}

/// A JSON answer decodes as JSON, although `application/*` after it also matches its media type.
#[tokio::test]
async fn a_media_type_before_a_range_that_matches_it_keeps_its_decoder() {
    let products = Arc::new(Products::default());
    let got = served(&products).get_order_invoice(7).await;
    let Ok(ops::get_order_invoice::Response::Ok(ops::get_order_invoice::OkBody::Json(invoice))) = got else {
        panic!("not decoded as JSON: {got:?}");
    };
    assert_eq!(invoice.order_id, 7);
}

/// A required parameter with one allowed value takes no argument: the client sends that value and the server checks it.
#[tokio::test]
async fn a_parameter_with_one_value_is_sent_without_an_argument() {
    let products = Arc::new(Products::default());
    let sent = ops::list_beta_orders::Params::new();
    let got = served(&products).list_beta_orders(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::list_beta_orders::Response::NoContent));
    assert_eq!(products.last(), Some(sent));
}

/// The params builder fills in each default that the caller leaves out, and keeps each value it sets.
#[tokio::test]
async fn a_query_parameter_left_out_arrives_as_its_default() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    let omitted = ops::get_products_search::builders::Params {}.build().unwrap_or_else(|e| panic!("{e}"));
    let filled =
        types::builders::ProductSearch { lang: "en", brand: "", sku: "HONEY", category: "food", limit: 20 }.build();
    let got = client.get_products_search(omitted).await.ok();
    assert_eq!(got, Some(ops::get_products_search::Response::Ok(filled)));
    let sent = ops::get_products_search::builders::Params {}.lang("de").brand("Acme").sku("JAM").category("spreads");
    let sent = sent.limit(5).build().unwrap_or_else(|e| panic!("{e}"));
    let kept =
        types::builders::ProductSearch { lang: "de", brand: "Acme", sku: "JAM", category: "spreads", limit: 5 }.build();
    assert_eq!(client.get_products_search(sent).await.ok(), Some(ops::get_products_search::Response::Ok(kept)));
}

/// A text query string is the query: indexed brackets, which OpenAPI does not define, reach the server as pairs.
#[tokio::test]
async fn a_text_query_string_is_sent_as_the_query() {
    let products = Arc::new(Products::default());
    let sent = ops::lookup_orders::Params::new().q("expand[0]=customer&expand[1]=invoice");
    let got = served(&products).lookup_orders(sent).await;
    assert_eq!(got.ok(), Some(ops::lookup_orders::Response::NoContent));
    let arrived = ops::lookup_orders::Params::new().q("expand%5B0%5D=customer&expand%5B1%5D=invoice");
    assert_eq!(products.last(), Some(arrived));
}

/// A query string of another media type arrives as the string that the client sent.
#[tokio::test]
async fn a_query_string_of_another_media_type_arrives_as_sent() {
    let products = Arc::new(Products::default());
    let sent = ops::select_orders::Params::new().path("$.lines[?@.price > 10 && @.sku == 'A&B']");
    let got = served(&products).select_orders(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::select_orders::Response::NoContent));
    assert_eq!(products.last(), Some(sent));
}

/// A JSON query string decodes as a JSON body does: a string is no integer, and one value is no list.
#[tokio::test]
async fn a_json_query_string_decodes_as_json() {
    let products = Arc::new(Products::default());
    let filter = types::builders::FilterOrdersFilter {}.status("open & paid").lines(vec![1, 2]).build();
    let sent = ops::filter_orders::builders::Params { filter }.build();
    let got = served(&products).filter_orders(sent.clone()).await;
    assert_eq!(got.ok(), Some(ops::filter_orders::Response::NoContent));
    assert_eq!(products.last(), Some(sent));
    let service = api::Server::new(Arc::clone(&products)).into_service();
    for filter in ["%7B%22lines%22:%5B%221%22%5D%7D", "%7B%22lines%22:1%7D", "%7B"] {
        let req = new_request("GET", "/orders/filter".to_owned(), vec![filter.to_owned()]).unwrap();
        assert_eq!(service.handle(req).await.status(), StatusCode::BAD_REQUEST, "{filter}");
    }
}

/// A declared `HEAD` operation answers for itself: its empty body says nothing of the `GET`, so it sends no
/// `Content-Length`.
#[tokio::test]
async fn a_declared_head_sends_no_content_length() {
    let service = api::Server::new(Products::default()).into_service();
    let answer = service.handle(new_request("HEAD", "/products/9".to_owned(), vec![]).unwrap()).await;
    assert_eq!((answer.status().as_u16(), answer.headers().get("content-length")), (200, None));
}

/// The span of a method that the description adds (`COPY`) records that method and not `_OTHER`.
#[tokio::test]
#[expect(deprecated, reason = "`oauth2` is deprecated in the description on purpose")]
async fn the_span_names_an_additional_method() {
    let service = api::Server::new(Products::default()).into_service();
    let client = api::Client::new("", service).unwrap().with_oauth2("t");
    let copy = ops::copy_products::Params::new();
    let (answer, records) = wide_events::recorded(async move { client.copy_products(copy).await.ok() }).await;
    assert_eq!(answer, Some(ops::copy_products::Response::NoContent));
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["http.request.method"], "COPY");
}

/// `listProducts` in each media type that `Accept` can choose with its query, cookie and header parameters.
#[tokio::test]
#[expect(deprecated, reason = "`X-Rate` is deprecated in the description on purpose")]
async fn list_products_answers_in_the_media_type_asked_for() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    for (media, body) in [
        (ops::list_products::MediaType::Json, ops::list_products::OkBody::Json(vec![honey()])),
        (ops::list_products::MediaType::Jsonl, ops::list_products::OkBody::Jsonl(vec![honey()].into())),
    ] {
        let sent = ops::list_products::Params::new()
            .limit(5.try_into().unwrap_or_else(|e| panic!("{e}")))
            .tags(vec!["a".to_owned(), "b c".to_owned()])
            .filter([("color".to_owned(), "red".to_owned())].into())
            .expand(vec!["category".to_owned(), "price list".to_owned()])
            .session("s1")
            .x_rate(3)
            .x_trace("01234567-89ab-4def-8123-456789abcdef".parse::<honig::UuidStr>().unwrap())
            .media_type(media);
        let got = client.list_products(sent.clone()).await;
        let want = ops::list_products::Response::Ok { body, x_next: Some("next".to_owned()), x_total: Some(1) };
        assert_eq!(got.ok(), Some(want), "{media:?}");
        assert_eq!(products.last(), Some(sent), "{media:?}");
    }
}

/// `createProduct` accepts JSON, `multipart/form-data` and `multipart/mixed` bodies.
#[tokio::test]
async fn create_product_reads_each_body_media_type() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    let product: types::ProductRequest =
        serde_json::from_value(json!({"name": "Honey", "kind": "jar"})).unwrap_or_else(|e| panic!("{e}"));
    let form = types::builders::CreateProductBodyRequest {}.meta(product.clone()).photo(vec![1, 2, 3]).build().unwrap();
    let part: std::collections::BTreeMap<String, serde_json::Value> = [("a".to_owned(), json!(1))].into();
    for body in [
        ops::create_product::Body::Json(product),
        ops::create_product::Body::FormData(form),
        ops::create_product::Body::Mixed(vec![part]),
    ] {
        let sent = ops::create_product::Params::new(body);
        let got = client.create_product(sent.clone()).await;
        assert_eq!(got.ok(), Some(ops::create_product::Response::Created), "{sent:?}");
        assert_eq!(products.last(), Some(sent));
    }
}

/// `QUERY` carries a body, and `search` answers with server-sent events.
#[tokio::test]
async fn query_and_event_stream_operations_round_trip() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    let sent = ops::search_products::Params::new().body([("kind".to_owned(), json!("candle"))]);
    assert_eq!(
        client.search_products(sent.clone()).await.ok(),
        Some(ops::search_products::Response::Ok(vec![honey()]))
    );
    assert_eq!(products.last(), Some(sent));
    let q = types::builders::SearchQ {}.term("honey").page(2).build();
    let sent = ops::search::Params::new().q(q);
    let want = vec![types::SearchOkItem::new(types::SearchOkItemData(honey()))];
    let found = (async {
        use futures_util::TryStreamExt as _;
        let Ok(Streamed::Stream(items)) = client.search(sent.clone()).await else { panic!("the stream") };
        items.no_reconnect().try_collect::<Vec<_>>().await
    })
    .await;
    assert_eq!(found.ok(), Some(want));
    assert_eq!(products.last(), Some(sent));
}

/// `putBlob` goes to its path's own server and streams raw bytes both ways.
#[tokio::test]
async fn a_blob_goes_to_its_own_server_and_back() {
    let products = Arc::new(Products::default());
    let client = served(&products);
    let sent = ops::put_blob::Params::new("1", api::Blob::from(vec![1, 2, 3]));
    let got = client.put_blob(ops::put_blob::Server::Regional, sent).await;
    let want = ops::put_blob::Response::Ok {
        body: vec![1, 2, 3].into(),
        x_size: Some(3),
        x_quota: types::PutBlobOkXQuota::new(10),
    };
    assert_eq!(got.ok(), Some(want));
}

/// `getBlob` streams its bytes and answers `304` to an `If-None-Match` that names its `ETag`.
#[tokio::test]
async fn a_blob_with_its_etag_is_not_modified() {
    let client = served(&Arc::new(Products::default()));
    let got = client.get_blob(ops::get_blob::Server::Regional, ops::get_blob::Params::new("abc")).await;
    let Ok(ops::get_blob::Response::Ok { body, etag }) = got else { panic!("the blob: {got:?}") };
    assert_eq!((body.collect().await.ok(), etag.as_deref()), (Some(b"abc".to_vec()), Some("\"3\"")));
    let current = ops::get_blob::Params::new("abc").if_none_match("\"3\"");
    let got = client.get_blob(ops::get_blob::Server::Regional, current).await;
    assert!(matches!(got, Ok(ops::get_blob::Response::NotModified { .. })), "{got:?}");
}

/// An optional streamed body is present when the request frames one, with or without `Content-Type`.
#[cfg(feature = "axum")]
#[tokio::test]
async fn an_optional_streamed_body_without_a_media_type_is_present() {
    use tower::ServiceExt;
    let send = |body: &'static str| async move {
        let mut req = Request::post("/blobs/1").header("host", "localhost");
        if !body.is_empty() {
            req = req.header("content-length", body.len());
        }
        let service = api::Server::new(Products::default()).into_service();
        let resp = service.oneshot(req.body(axum::body::Body::from(body)).unwrap()).await.unwrap();
        http_body_util::BodyExt::collect(resp.into_body()).await.unwrap().to_bytes()
    };
    assert_eq!(send("hello").await, r#"{"bytes":5}"#);
    assert_eq!(send("").await, "{}");
}

use crate::malformed;

static FIXTURE: malformed::Fixture = malformed::Fixture {
    routes: &[
        (ops::submit_form::METHOD, ops::submit_form::PATH),
        (ops::get_blob::METHOD, ops::get_blob::PATH),
        (ops::put_blob::METHOD, ops::put_blob::PATH),
        (ops::append_blob::METHOD, ops::append_blob::PATH),
        (ops::list_products::METHOD, ops::list_products::PATH),
        (ops::create_product::METHOD, ops::create_product::PATH),
        (ops::search_products::METHOD, ops::search_products::PATH),
        (ops::copy_products::METHOD, ops::copy_products::PATH),
        (ops::get_product::METHOD, ops::get_product::PATH),
        (ops::put_product::METHOD, ops::put_product::PATH),
        (ops::delete_product::METHOD, ops::delete_product::PATH),
        (ops::options_product::METHOD, ops::options_product::PATH),
        (ops::head_product::METHOD, ops::head_product::PATH),
        (ops::patch_product::METHOD, ops::patch_product::PATH),
        (ops::trace_product::METHOD, ops::trace_product::PATH),
        (ops::search::METHOD, ops::search::PATH),
    ],
    segments: &["7"],
    query_names: &[
        "tags",
        "limit",
        "legacy",
        "filter",
        "filter[a]",
        "filter[b]",
        "expand[]",
        "empty",
        "q",
        "url",
        "kind",
        "page",
    ],
    header_names: &["X-Key", "X-Trace", "X-Rate"],
};

proptest::proptest! {
    #![proptest_config(malformed::config())]

    #[test]
    fn malformed_requests_get_a_client_error(case in malformed::case(&FIXTURE)) {
        malformed::check(api::Server::new(Products::default()).into_service(), &case)?;
    }
}

/// A checked type runs its checks on the JSON text of the body, and an error inside it still says where, through
/// every nested checked type on the way.
#[test]
fn a_whole_float_in_free_form_json_of_a_union_is_an_integer() {
    let attributes =
        json_decode::<types::ProductAttributes, _>(Some(200), br#"[3.0, -0, 1.5, {"weight": 2.0}]"#).unwrap();
    assert_eq!(serde_json::to_string(&attributes).unwrap(), r#"[3,0,1.5,{"weight":2}]"#);
    let escaped = json_decode::<types::ProductAttributes, _>(Some(200), br#"{"note": "\"fragile\"", "weight": 2.0}"#);
    assert_eq!(serde_json::to_string(&escaped.unwrap()).unwrap(), r#"{"note":"\"fragile\"","weight":2}"#);
}

#[test]
fn an_error_inside_a_checked_value_keeps_its_pointer() {
    let pointer = |body: &[u8]| match json_decode::<types::ProductRequest, _>(Some(200), body) {
        Err(api::ClientError::Decode { pointer, .. }) => pointer,
        other => panic!("{other:?}"),
    };
    let nested = br#"{"name": "Honey", "kind": "jar", "owner": {"children": [{"children": 5}]}}"#;
    assert_eq!(pointer(nested), "/owner/children/0/children");
    assert_eq!(pointer(br#"{"name": "Honey", "kind": "jar", "tags": "x"}"#), "/tags");
}

/// Returns the status and body of the answer to `appendBlob` sent `frames` of `content_type` one at a time.
async fn append_in_frames(products: &Arc<Products>, content_type: &str, frames: [&'static [u8]; 2]) -> (u16, String) {
    use tower::ServiceExt as _;
    let service = api::Server::new(Arc::clone(products)).into_service();
    let frames = frames.into_iter().map(|f| Ok::<_, Infallible>(Frame::data(bytes::Bytes::from_static(f))));
    let request = Request::post("/blobs/1")
        .header("host", "localhost")
        .header(header::AUTHORIZATION, "Bearer t")
        .header(header::CONTENT_TYPE, content_type)
        .body(http_body_util::StreamBody::new(futures_util::stream::iter(frames)))
        .unwrap();
    let response = service.oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let body = http_body_util::BodyExt::collect(response.into_body()).await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

/// `appendBlob` takes JSON or bytes. The JSON is read whole before it decodes; the bytes reach the handler as they
/// arrive.
#[tokio::test]
async fn a_json_body_next_to_a_binary_one_is_read_whole() {
    let products = Arc::new(Products::default());
    let json = append_in_frames(&products, "application/json", [b"\"ab", b"c\""]).await;
    assert_eq!(json, (200, r#"{"bytes":3}"#.to_owned()));
    let binary = append_in_frames(&products, "application/octet-stream", [b"ab", b"cd"]).await;
    assert_eq!(binary, (200, r#"{"bytes":4}"#.to_owned()));
    assert_eq!(products.last(), Some(true), "the bytes were streamed");
}

/// A binary body accepts the bytes as they are: `new` converts a `Vec<u8>` into the `Blob`.
#[test]
fn a_blob_body_accepts_bytes() {
    let params = api::operations::put_blob::Params::new("1", vec![1, 2, 3]);
    assert_eq!(params.id, "1");
}

#[test]
fn const_properties_are_unit_types() {
    // `kind: {const: image}` is required. It is a unit struct and not a `String`.
    let note = types::ImageNote::new("https://x");
    let filled = json!({"kind": "image", "url": "https://x", "width": 64, "frame": {"color": "white", "width": 2},
        "sizes": [320, 640], "public": false, "encoding": "png", "source": "upload"});
    assert_eq!(serde_json::to_value(&note).unwrap(), filled);
    assert_eq!(types::ImageNoteKind::VALUE, "image");
    let wrong = json!({"kind": "text", "url": "https://x"});
    assert!(serde_json::from_value::<types::ImageNote>(wrong).is_err(), "only `image` decodes");
}

#[test]
fn optional_const_properties_hold_only_their_value() {
    let t: types::TextNote = serde_json::from_value(json!({"kind": "text", "text": "hi"})).unwrap();
    assert_eq!(t.as_ref().kind, Some(types::TextNoteKind));
    let none: types::TextNote = serde_json::from_value(json!({"text": "hi"})).unwrap();
    assert_eq!(none.as_ref().kind, None);
}

/// An optional property that may not be `null` is absent or has a value: `null` is refused, and an absent one is
/// left out again.
#[test]
fn an_optional_property_refuses_null() {
    let absent: types::TextNote = serde_json::from_value(json!({"text": "hi"})).unwrap();
    assert_eq!(serde_json::to_value(&absent).unwrap(), json!({"text": "hi"}));
    let null = serde_json::from_value::<types::TextNote>(json!({"text": "hi", "point": null}));
    assert!(null.is_err(), "`point` is no nullable array");
}

#[test]
fn fixed_length_arrays_are_rust_arrays() {
    let t: types::TextNote = serde_json::from_value(json!({"text": "hi"})).unwrap();
    assert_eq!(t.as_ref().point, None);
    let full: types::TextNote =
        serde_json::from_value(json!({"text": "hi", "point": [1.5, 2.5], "rgb": [1, 2, 3]})).unwrap();
    let (point, rgb): (Option<[f64; 2]>, Option<[u8; 3]>) =
        (full.as_ref().point, full.as_ref().rgb.clone().map(Into::into));
    assert_eq!((point, rgb), (Some([1.5, 2.5]), Some([1, 2, 3])));
    let short = json!({"text": "hi", "point": [1.5]});
    assert!(serde_json::from_value::<types::TextNote>(short).is_err(), "a point has exactly 2 numbers");
    let repeated = json!({"text": "hi", "rgb": [1, 1, 2]});
    assert!(serde_json::from_value::<types::TextNote>(repeated).is_err(), "`uniqueItems` on a fixed length");
}

/// A decimal that `format: decimal128` beside its `$ref` restricts refuses more than 34 significant digits.
#[test]
fn a_decimal128_beside_the_ref_of_a_decimal_is_checked() {
    let settle = |amount: &str| serde_json::from_str::<types::Settlement>(&format!(r#"{{"amount":{amount}}}"#)).is_ok();
    assert!(settle("1.5"));
    assert!(!settle("12345678901234567890123456789012345"), "35 significant digits");
}

#[test]
fn a_default_next_to_a_ref_fills_the_field() {
    // `width: {$ref: Pixels, default: 64}`. `Pixels` is an integer alias declared after `ImageNote`.
    let note: types::ImageNote = serde_json::from_value(json!({"kind": "image", "url": "https://x"})).unwrap();
    let width: types::Pixels = note.width;
    assert_eq!(width, 64);
}

#[test]
fn an_object_or_list_default_fills_the_field() {
    let note: types::ImageNote = serde_json::from_value(json!({"kind": "image", "url": "https://x"})).unwrap();
    assert_eq!((note.frame.color.as_deref(), note.frame.width), (Some("white"), Some(2)));
    assert_eq!(note.sizes, [320, 640]);
}

/// A default of a nullable union fills the field when the value is missing, and `null` stays `null`. A default of
/// a one-value `enum` or a `const` fills its field too.
#[test]
fn a_nullable_or_one_value_default_fills_the_field() {
    let note: types::ImageNote = serde_json::from_value(json!({"kind": "image", "url": "https://x"})).unwrap();
    assert_eq!(note.public, Some(false));
    assert_eq!((note.encoding, note.source), (types::ImageNoteEncoding, types::ImageNoteSource));
    let hidden = json!({"kind": "image", "url": "https://x", "public": null});
    assert_eq!(serde_json::from_value::<types::ImageNote>(hidden).unwrap().public, None);
}

#[test]
fn nested_one_of_variants_are_pascal_case() {
    let point: types::Crop = serde_json::from_value(json!({"x": 1, "y": 2})).unwrap();
    let types::CropVariants::Offset(types::CropOffset::Point(inner)) = point.as_ref() else { panic!("{point:?}") };
    assert_eq!((inner.x, inner.y), (Some(1), Some(2)));
}

/// A value that does not write out as JSON (a `NaN`) cannot be checked: building it fails, and the checks never run on
/// `null` in its place.
#[test]
fn a_value_that_does_not_write_out_does_not_build() {
    let built = types::builders::TextNoteProperties { text: "hi" }.point([f64::NAN, 0.0]).build();
    let err = built.and_then(types::TextNote::try_from).expect_err("NaN is no JSON number");
    assert!(err.to_string().contains("NaN") || err.to_string().contains("finite"), "{err}");
}

/// A value that matches both object branches of an `anyOf` decodes as the one that keeps the most of its members, so
/// it encodes back whole. A value that only one branch's properties fill decodes as that one.
#[test]
fn an_any_of_keeps_every_member_that_a_matching_branch_declares() {
    let honey = json!({"name": "Acacia honey", "price": 900});
    let decoded: types::Overlap = serde_json::from_value(honey.clone()).unwrap();
    assert_eq!(serde_json::to_value(&decoded).unwrap(), honey);
    let named = json!({"name": "Acacia honey"});
    assert_eq!(serde_json::to_value(serde_json::from_value::<types::Overlap>(named.clone()).unwrap()).unwrap(), named);
}

/// A branch with a decimal decodes from the JSON text: the ranking holds there too, and every digit stays.
#[test]
fn an_any_of_with_a_decimal_branch_keeps_its_members_and_digits() {
    let text = r#"{"name":"Acacia honey","amount":12345678901234567.89}"#;
    let decoded: types::PricedOverlap = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_string(&decoded).unwrap(), text);
}

/// A `oneOf` without a discriminator refuses a value that two branches match: it never decodes it as the first.
#[test]
fn a_one_of_refuses_a_value_that_two_branches_match() {
    let refused = serde_json::from_value::<types::OneOfOverlap>(json!({"name": "Acacia honey", "price": 900}));
    assert!(refused.unwrap_err().to_string().contains("matches 2 of `oneOf`"));
}

/// A map whose values have only read-only properties sends `{}` for each key, and decodes each key back.
#[test]
fn a_map_of_read_only_objects_sends_each_key() {
    let tasting = types::builders::TastingRequest {}
        .judges([("ana".to_owned(), types::TastingJudgesValueRequest::new())])
        .build();
    let sent = serde_json::to_value(&tasting).unwrap();
    assert_eq!(sent, json!({"judges": {"ana": {}}}));
    let back: types::TastingRequest = serde_json::from_value(sent).unwrap();
    assert_eq!(back, tasting);
}

/// Names keep the letters of every script, and drop only what no identifier contains, such as the ideographic full stop.
#[test]
fn names_keep_their_letters() {
    let listing: types::Listing =
        serde_json::from_value(json!({"Preço por Frasco": 7.5, "estoque": "在庫切れ。"})).unwrap();
    assert_eq!(format!("{listing:?}"), "Listing { preço_por_frasco: Some(7.5), estoque: Some(在庫切れ) }");
}

/// Each shelf checks its own jars, so the list of shelves checks none a second time and still refuses a jar without
/// its `sku`.
#[test]
fn a_list_of_checked_items_still_refuses_a_bad_item() {
    let shelves: types::Shelves = serde_json::from_value(json!([[{"sku": "acacia"}], []])).unwrap();
    assert_eq!(serde_json::to_value(&shelves).unwrap(), json!([[{"sku": "acacia"}], []]));
    assert!(serde_json::from_value::<types::Shelves>(json!([[{"sku": "acacia"}], [{}]])).is_err());
}

/// The length and pattern of base64 text hold in a list and in a map: on decoding and on building.
#[test]
fn base64_text_in_a_list_or_a_map_is_checked() {
    fn decodes<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> bool {
        serde_json::from_value::<T>(value).is_ok()
    }
    let (abc, abcd, zzz) = ("YWJj", "YWJjZA==", "enp6");
    assert!(decodes::<types::Stamps>(json!([abc])) && !decodes::<types::Stamps>(json!([abc, abcd])));
    assert!(decodes::<types::StampSheets>(json!([[abc]])) && !decodes::<types::StampSheets>(json!([[abc], [zzz]])));
    assert!(decodes::<types::StampsByLot>(json!({"a": abc})) && !decodes::<types::StampsByLot>(json!({"a": abcd})));
    assert!(decodes::<types::MergedStamps>(json!([abc])) && !decodes::<types::MergedStamps>(json!([abc, abcd])));
    let bytes = |text: &str| api::Binary::from(text.as_bytes().to_vec());
    assert!(types::StampsItem::try_from(bytes("abc")).is_ok());
    assert!(types::StampsItem::try_from(bytes("abcd")).is_err());
    assert!(types::StampSheetsItemItem::try_from(bytes("zzz")).is_err());
    assert!(types::StampsByLotValue::try_from(bytes("abcd")).is_err());
    assert!(types::MergedStamps::try_from(vec![bytes("abc")]).is_ok());
    assert!(types::MergedStamps::try_from(vec![bytes("abc"), bytes("abcd")]).is_err());
}

/// An `anyOf` whose object branches one value can match together decodes every branch that accepts the value, and
/// encodes back every property of each.
#[test]
fn an_any_of_of_overlapping_objects_keeps_every_branch() {
    let both = json!({"capture_method": "manual", "installments": 3, "setup_future_usage": "off_session"});
    let options: types::CardOptions = serde_json::from_value(both.clone()).unwrap();
    assert_eq!(options.settings.as_ref().and_then(|s| s.installments), Some(3));
    assert_eq!(options.client_settings.as_ref().and_then(|c| c.setup_future_usage.as_deref()), Some("off_session"));
    assert_eq!(serde_json::to_value(&options).unwrap(), both);
    let different = types::CardOptions {
        settings: Some(types::builders::CardSettings {}.capture_method("manual").build()),
        client_settings: Some(types::builders::CardClientSettings {}.capture_method("automatic").build()),
    };
    assert!(serde_json::to_value(&different).is_err(), "two branches give capture_method different values");
    assert!(serde_json::from_value::<types::CardOptions>(json!(3)).is_err(), "no branch");
}

/// An object that two branches of an `anyOf` declare with other members encodes with the members of both, alone and in a
/// list. Two values of one member still differ.
#[test]
fn an_any_of_merges_an_object_that_its_branches_share() {
    let sent = json!({"size": {"weight": 4, "height": 9, "depth": 2}, "lines": [{"sku": "ACA-1", "quantity": 3}]});
    let mut shipment: types::Shipment = serde_json::from_value(sent.clone()).unwrap();
    assert_eq!(serde_json::to_value(&shipment).unwrap(), sent);
    let pallet = shipment.pallet_shipment.as_mut().unwrap();
    pallet.size.as_mut().unwrap().depth = Some(2.5);
    assert!(serde_json::to_value(&shipment).is_err(), "two branches give depth different values");
}

/// A client call accepts the value of an `anyOf` whose branches match together, and of one that is a type of the crate.
#[tokio::test]
async fn a_call_accepts_an_any_of_of_overlapping_objects() {
    let products = Arc::new(Products::default());
    let body = json!({"capture_method": "manual", "installments": 3, "setup_future_usage": "off_session"});
    let options: types::CardOptions = serde_json::from_value(body).unwrap();
    let saved = served(&products).save_card_options(options.clone()).await;
    assert_eq!(saved.ok(), Some(ops::save_card_options::Response::NoContent));
    assert_eq!(products.last(), Some(ops::save_card_options::Params::new(options)));
    let limit = serde_json::Number::from(500);
    let set = served(&products).set_card_limit(limit.clone()).await;
    assert_eq!(set.ok(), Some(ops::set_card_limit::Response::NoContent));
    assert_eq!(products.last(), Some(ops::set_card_limit::Params::new(limit)));
}

/// A union with two branches of one Rust type decodes the first of them and encodes it back.
#[test]
fn two_branches_of_one_type_decode_and_encode() {
    fn back<T: serde::de::DeserializeOwned + serde::Serialize>(value: &serde_json::Value) -> serde_json::Value {
        serde_json::to_value(serde_json::from_value::<T>(value.clone()).unwrap()).unwrap()
    }
    assert_eq!(back::<types::StockQuery>(&json!(4)), json!(4));
    assert_eq!(back::<types::PaintOrder>(&json!({"tins": 3})), json!({"tins": 3}));
    assert_eq!(back::<types::JarWeight>(&json!(1.5)), json!(1.5));
}

/// A header parameter of the name of the API key is sent once: the server verifies and decodes its value. Without one
/// the client sends the credential.
#[tokio::test]
async fn an_api_key_that_is_a_parameter_too_is_sent_once() {
    let client = served(&Arc::new(Products::default())).with_api_key("credential");
    let opened = client.open_till(ops::open_till::Params::new(4).x_key("parameter")).await;
    assert_eq!(opened.ok(), Some(ops::open_till::Response::Ok(vec!["parameter".to_owned(); 2])));
    let opened = client.open_till(4).await;
    assert_eq!(opened.ok(), Some(ops::open_till::Response::Ok(vec!["credential".to_owned(); 2])));
}

/// Each value of a map meets the keywords of its schema, in a pattern and in a map of maps too. A refused one points at
/// its key.
#[test]
fn a_map_checks_the_keywords_of_its_values() {
    fn accepts<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<(), String> {
        serde_json::from_value::<T>(value).map(drop).map_err(|e| e.to_string())
    }
    accepts::<types::ShelfTags>(json!({"A1": ["dry", "low"]})).unwrap();
    let refused = accepts::<types::ShelfTags>(json!({"A1": [], "B/2": ["dry", "low", "wide"]})).unwrap_err();
    assert!(refused.contains("/B~12"), "{refused}");
    accepts::<types::ShelfOwners>(json!({"A1": "Mara"})).unwrap();
    accepts::<types::ShelfOwners>(json!({"A1": "nobody"})).unwrap_err();
    accepts::<types::ShelfCodes>(json!({"A1": "abc"})).unwrap();
    accepts::<types::ShelfCodes>(json!({"A1": "abcd"})).unwrap_err();
    accepts::<types::ShelfNotes>(json!({"A1": ["full"]})).unwrap();
    accepts::<types::ShelfNotes>(json!({"A1": []})).unwrap_err();
    accepts::<types::ShelfCounts>(json!({"counts": {"A1": {"ACA-1": [4]}}})).unwrap();
    let refused = accepts::<types::ShelfCounts>(json!({"counts": {"A1": {"ACA-1": [4, 5]}}})).unwrap_err();
    assert!(refused.contains("/A1/ACA-1"), "{refused}");
    let tags = std::collections::BTreeMap::from([("A1".to_owned(), vec![String::new(); 3])]);
    assert!(types::ShelfTags::try_from(tags).is_err(), "a value that your code builds is checked too");
}

/// A required property that `properties` does not declare is a field: a value without it is refused, and one with it
/// encodes it back.
#[test]
fn an_undeclared_required_property_is_a_field() {
    fn back<T: serde::de::DeserializeOwned + serde::Serialize>(value: &serde_json::Value) -> serde_json::Value {
        serde_json::to_value(serde_json::from_value::<T>(value.clone()).unwrap()).unwrap()
    }
    for sent in [json!({"weight": {"kg": 4}, "Weight": 3}), json!({"weight": null, "Weight": 3})] {
        assert_eq!(back::<types::Stillage>(&sent), sent);
    }
    serde_json::from_value::<types::Stillage>(json!({"Weight": 3})).unwrap_err();
    let built = types::builders::Stillage { weight: 3, weight2: "heavy" }.build();
    assert_eq!(serde_json::to_value(&built).unwrap(), json!({"weight": "heavy", "Weight": 3}));
    let labels = json!({"front": "up", "back": "down"});
    assert_eq!(back::<types::StillageLabels>(&labels), labels);
    serde_json::from_value::<types::StillageLabels>(json!({"back": "down"})).unwrap_err();
    serde_json::from_value::<types::StillageLabels>(json!({"front": "upwards"})).unwrap_err();
    let sides = json!({"side_left": 1, "side_right": 2});
    assert_eq!(back::<types::StillageSides>(&sides), sides);
    serde_json::from_value::<types::StillageSides>(json!({"side_right": 2})).unwrap_err();
    let slot = json!({"via": "BikeSlot", "bike": 7});
    assert_eq!(back::<types::DeliverySlot>(&slot), slot);
}

/// A link from an optional text of the response calls the linked operation with it, and is `None` without one.
#[tokio::test]
async fn a_link_from_an_optional_text_calls_its_operation() {
    let client = served(&Arc::new(Products::default()));
    let Ok(ops::get_main_scale::Response::Ok(scale)) = client.get_main_scale().await else { panic!("the scale") };
    let spare = ops::get_main_scale::links::spare(&scale).unwrap();
    let answer = client.get_scale(spare).await;
    assert_eq!(answer.ok(), Some(ops::get_scale::Response::Ok(ops::responses::Scale::Plain("B2".to_owned()))));
    assert_eq!(ops::get_main_scale::links::spare(&types::Scale::new()), None);
}

/// A response link fills the linked operation's parameters from a response pointer, a request parameter and a
/// constant. A pointer to nothing stays `None`.
#[test]
fn links_read_pointers_requests_and_constants() {
    let limit = types::ListProductsLimit::try_from(25).unwrap();
    let request = ops::list_products::Params::new().limit(limit);
    let body = json!([{"id": 3}]);
    assert_eq!(ops::list_products::links::first(&body).map(|p| p.product_id), Some(3));
    let again = ops::list_products::links::again(&request);
    assert_eq!((again.limit, again.empty.as_deref()), (Some(limit), Some("all")));
    assert_eq!(ops::list_products::links::first(&json!([])), None);
}

/// A link from an optional or a nullable field to a required parameter has no value when the field has none.
#[test]
fn a_link_from_a_field_that_may_be_absent_may_have_no_value() {
    let replaced: types::PutProductOk = serde_json::from_value(json!({"replacedBy": 3, "bundleOf": null})).unwrap();
    assert_eq!(ops::put_product::links::replacement(&replaced), Some(ops::get_product::Params::new(3)));
    assert_eq!(ops::put_product::links::bundle(&replaced), None);
    assert_eq!(ops::put_product::links::replacement(&types::PutProductOk::new()), None);
}

/// A union decodes a value that no typed branch accepts only when a branch accepts any value.
#[test]
fn a_union_with_a_branch_of_any_value_keeps_the_rest() {
    let remark: types::Remark = serde_json::from_value(serde_json::json!(true)).unwrap();
    assert_eq!(remark, types::Remark::Other(serde_json::json!(true)));
    assert!(serde_json::from_value::<types::Price>(serde_json::json!(true)).is_err());
}

/// Keywords of a whole object or union beside its properties or branches hold for every value of it.
#[test]
fn keywords_of_a_whole_value_hold() {
    fn decodes<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> bool {
        serde_json::from_value::<T>(value).is_ok()
    }
    assert!(
        decodes::<types::ShelfSide>(json!({"side": "left"})) && !decodes::<types::ShelfSide>(json!({"side": "up"}))
    );
    assert!(
        decodes::<types::LabelTags>(json!({"x-size": 3})) && !decodes::<types::LabelTags>(json!({"x-size": "big"}))
    );
    assert!(decodes::<types::TopShelf>(json!({"level": 1})) && !decodes::<types::TopShelf>(json!({"level": 2})));
    assert!(decodes::<types::ShortKeys>(json!({"sku": "a"})) && !decodes::<types::ShortKeys>(json!({"tmp": "a"})));
    assert!(decodes::<types::Bin>(json!("b")) && !decodes::<types::Bin>(json!("c")));
    assert!(decodes::<types::BinTags>(json!({"x-a": 1})) && !decodes::<types::BinTags>(json!({"x-a": "a"})));
    assert!(decodes::<types::Crate>(json!(["a"])) && !decodes::<types::Crate>(json!(["a", "b"])));
    assert!(decodes::<types::Pallet>(json!([3, 0])) && !decodes::<types::Pallet>(json!([3])));
}

/// An `anyOf` whose branches each declare a property that the other lacks decodes a value of both into both, so it
/// encodes back whole.
#[test]
fn an_any_of_tie_encodes_back_whole() {
    let text = r#"{"name":"Acacia honey","color":"black","price":"900"}"#;
    let tie: types::Tie = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_value(&tie).unwrap(), serde_json::from_str::<serde_json::Value>(text).unwrap());
}

/// Keywords beside a `$ref` to a checked type are checked on the value that it wraps, which the generated code reads
/// with `as_ref`: a checked type does not dereference to it.
#[test]
fn keywords_beside_a_checked_type_check_its_value() {
    let line =
        |sku: &str, quantity: i64| serde_json::from_value::<types::Line>(json!({"sku": sku, "quantity": quantity}));
    assert!(line("ACA-0042", 5).is_ok());
    assert!(line("AC", 5).is_err(), "minLength beside the $ref");
    assert!(line("ACA-0042-XL", 5).is_err(), "maxLength of Sku");
    assert!(line("ACA-0042", 0).is_err(), "minimum beside the $ref");
    assert!(line("ACA-0042", 101).is_err(), "maximum of Quantity");
}

/// A `oneOf` decodes a JSON value as it decodes its text. Two branches that only an unpinned discriminator tells apart
/// both match `{"kind": "Tin", "sealed": true}`, and only `Bottle` matches `{"kind": "Tin", "sealed": 5}`: `sealed` is
/// undeclared there and a boolean in `Tin`.
#[test]
fn a_one_of_decodes_a_value_as_its_text() {
    for text in [r#"{"kind":"Tin","sealed":5}"#, r#"{"kind":"Bottle","sealed":5}"#, r#"{"kind":"Tin","sealed":true}"#] {
        let by_text = serde_json::from_str::<types::Pack>(text).map_err(|e| e.to_string());
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        let by_value = serde_json::from_value::<types::Pack>(value).map_err(|e| e.to_string());
        assert_eq!(by_text, by_value, "{text}");
    }
}

/// `dependentRequired` of a name that the struct does not declare, or of one whose default would hide its absence,
/// refuses an object that lacks it.
#[test]
fn dependent_required_refuses_an_absent_undeclared_or_defaulted_name() {
    let checkout = |v: serde_json::Value| serde_json::from_value::<types::Checkout>(v);
    assert!(checkout(json!({"card": "4111", "cvc": "123"})).is_ok());
    assert!(checkout(json!({})).is_ok(), "no card: nothing else is required");
    let missing = checkout(json!({"card": "4111"})).expect_err("no cvc");
    assert!(missing.to_string().contains("`cvc` is required when `card` is present"), "{missing}");
    let refund = |v: serde_json::Value| serde_json::from_value::<types::Refund>(v);
    assert!(refund(json!({"card": "4111", "cvc": "123"})).is_ok());
    assert!(refund(json!({"card": "4111"})).is_err(), "the default of cvc does not count as present");
}

/// `propertyNames` of an `enum` decodes each name as the enum.
#[test]
fn property_names_of_an_enum_decode_each_name() {
    let swatch = |v: serde_json::Value| serde_json::from_value::<types::Swatch>(json!({"colors": v}));
    assert!(swatch(json!({"red": "#f00", "green": "#0f0"})).is_ok());
    let other = swatch(json!({"blue": "#00f"})).expect_err("blue is not listed");
    assert!(other.to_string().contains("is not an allowed property name"), "{other}");
}

/// `dependentSchemas` of a name that the struct does not declare applies when that name is present.
#[test]
fn dependent_schemas_of_an_undeclared_name_apply_when_it_is_present() {
    let gift = |v: serde_json::Value| serde_json::from_value::<types::Gift>(v);
    assert!(gift(json!({})).is_ok());
    assert!(gift(json!({"wrap": true, "message": "Enjoy"})).is_ok());
    let missing = gift(json!({"wrap": true})).expect_err("wrap needs a message");
    assert!(missing.to_string().contains("`wrap` is present"), "{missing}");
}

/// `unevaluatedProperties` refuses a name that the properties, `allOf` and a matching `then` leave.
#[test]
fn unevaluated_properties_refuses_what_nothing_evaluates() {
    let bundle = |v: serde_json::Value| serde_json::from_value::<types::Bundle>(v);
    assert!(bundle(json!({"id": "b1", "size": 12, "label": "Tea set"})).is_ok());
    assert!(bundle(json!({"id": "b1", "size": 3})).is_ok());
    let small = bundle(json!({"id": "b1", "size": 3, "label": "Tea"})).expect_err("a size under 10 evaluates no label");
    assert!(small.to_string().contains("is not allowed (unevaluatedProperties)"), "{small}");
    assert!(bundle(json!({"id": "b1", "color": "red"})).is_err(), "a name that nothing evaluates");
}

/// `unevaluatedItems` refuses an item that `contains` does not match.
#[test]
fn unevaluated_items_refuses_what_contains_leaves() {
    let shelf = |v: serde_json::Value| serde_json::from_value::<types::Shelf>(json!({"slots": v}));
    assert!(shelf(json!([1, 2])).is_ok());
    let mixed = shelf(json!([1, "empty"])).expect_err("a string that contains does not match");
    assert!(mixed.to_string().contains("is not allowed (unevaluatedItems)"), "{mixed}");
}

/// `unevaluatedProperties` sees the names of a `dependentSchemas` schema only when its name is present.
#[test]
fn unevaluated_properties_see_dependent_schemas() {
    let engraving = |v: serde_json::Value| serde_json::from_value::<types::Engraving>(v);
    assert!(engraving(json!({"text": "For Ann", "font": "serif"})).is_ok());
    assert!(engraving(json!({"font": "serif"})).is_err(), "no text: nothing evaluates font");
    assert!(engraving(json!({"text": "For Ann"})).is_err(), "text needs a font");
}

/// An `if` that is no tagged union checks the value as `then` when it matches `if`, else as `else`.
#[test]
fn if_then_else_checks_the_value_as_its_branch() {
    let dimension = |unit: &str, value: f64| {
        serde_json::from_value::<types::Dimension>(json!({"unit": unit, "value": value})).is_ok()
    };
    assert!(dimension("cm", 250.0), "then allows up to 300");
    assert!(!dimension("cm", 350.0), "then refuses past 300");
    assert!(dimension("in", 100.0), "else allows up to 120");
    assert!(!dimension("in", 250.0), "else refuses past 120");
}

/// `not` refuses a value that decodes as the type of its schema.
#[test]
fn not_refuses_a_value_of_its_type() {
    let coupon = |code: &str| serde_json::from_value::<types::Coupon>(json!({"code": code})).is_ok();
    assert!(coupon("SAVE10"));
    assert!(!coupon("xmas"), "matches the pattern of not");
}

/// A tuple that no Rust tuple holds checks each item against its schema and refuses items past the prefix.
#[test]
fn an_open_length_tuple_checks_each_item() {
    let pair = |v: serde_json::Value| serde_json::from_value::<types::Pairing>(json!({"pair": v})).is_ok();
    assert!(pair(json!(["Acacia honey", 3])) && pair(json!(["Acacia honey"])));
    assert!(!pair(json!(["Acacia honey", "three"])), "the second item is an integer");
    assert!(!pair(json!(["Acacia honey", 3, 4])), "items: false");
}

/// `required` of a map refuses a map without those names.
#[test]
fn a_map_refuses_a_value_without_its_required_names() {
    let tagging = |v: serde_json::Value| serde_json::from_value::<types::Tagging>(json!({"tags": v})).is_ok();
    assert!(tagging(json!({"sku": "ACA-0042", "color": "gold"})));
    assert!(!tagging(json!({"color": "gold"})), "no sku");
}

/// A `maximum` beside the `$ref` of `additionalProperties` refuses a larger value.
#[test]
fn a_keyword_beside_the_ref_of_additional_properties_checks_each_value() {
    let stock = |v: serde_json::Value| serde_json::from_value::<types::ShelfStock>(v).is_ok();
    assert!(stock(json!({"shelf": "A1", "honey": 10})));
    assert!(!stock(json!({"shelf": "A1", "honey": 11})), "over the maximum");
}

/// An `anyOf` of required-only branches takes a value with at least one of the names.
#[test]
fn a_required_only_any_of_takes_one_name_or_more() {
    let build = |v: serde_json::Value| serde_json::from_value::<types::Build>(v).is_ok();
    assert!(build(json!({"source": "main"})) && build(json!({"buildType": "release"})));
    assert!(build(json!({"source": "main", "buildType": "release"})));
    assert!(!build(json!({})), "neither name");
}

/// Keywords beside a `$ref` to an object are checked: the `required` of the merged type, and `not` on its own.
#[test]
fn keywords_beside_a_ref_to_an_object_are_checked() {
    let parcel = |sized: serde_json::Value, plain: serde_json::Value| {
        serde_json::from_value::<types::Parcel>(json!({"sized": sized, "plain": plain})).is_ok()
    };
    assert!(parcel(json!({"grams": 500, "unit": "g"}), json!({})));
    assert!(!parcel(json!({"grams": 500}), json!({})), "sized requires a unit");
    assert!(!parcel(json!({"grams": 500, "unit": "g"}), json!({"grams": 5})), "plain matches not");
}

/// Keywords without `type` check the values of their kind and let the other kinds through, beside an implied shape
/// too.
#[test]
fn keywords_without_a_type_check_values_of_their_kind() {
    let field = |name: &str, v: serde_json::Value| serde_json::from_value::<types::Untyped>(json!({name: v})).is_ok();
    let cases = [
        ("kinds", vec![json!(5), json!("ab"), json!(true)], vec![json!(0), json!("abcd"), json!([1, 2, 3])]),
        ("unique", vec![json!({"id": 1}), json!([1, 2]), json!("x")], vec![json!({}), json!([1, 1])]),
        ("email", vec![json!("ann@example.com"), json!(5)], vec![json!("ann")]),
        ("contains", vec![json!([1, 6]), json!("x")], vec![json!([1])]),
        ("patterns", vec![json!({"f1": 1, "g": "x"}), json!(3)], vec![json!({"f1": "one"})]),
        ("names", vec![json!({"ab": 1}), json!([1])], vec![json!({"long": 1})]),
        ("depends", vec![json!({"a": 1, "b": 2}), json!([1])], vec![json!({"a": 1})]),
        (
            "conditional",
            vec![json!({"kind": "n", "x": 1}), json!({"kind": "s", "x": "t"})],
            vec![json!({"kind": "n", "x": "t"}), json!({"kind": "s", "x": 1})],
        ),
        ("shapeContains", vec![json!([3]), json!({"a": 1})], vec![json!([1]), json!({"a": "x"})]),
        ("shapeDepends", vec![json!({"a": 1, "b": 1}), json!({"x1": 1})], vec![json!({"a": 1}), json!({"x1": "s"})]),
        ("shapeRequired", vec![json!({"a": 1}), json!(5)], vec![json!({})]),
        ("shapeMinItems", vec![json!([1, 2]), json!("x")], vec![json!([1]), json!(["a", "b"])]),
        ("list", vec![json!([2, 4])], vec![json!([3])]),
        ("pair", vec![json!([1, "x"])], vec![json!(["a"])]),
        ("map", vec![json!({"k": 1})], vec![json!({"k": "one"})]),
        ("named", vec![json!({"a1": 1})], vec![json!({"b": 1})]),
        ("nothing", vec![], vec![json!(null), json!(1)]),
        ("code", vec![json!("abc")], vec![json!("abcde")]),
    ];
    for (name, valid, invalid) in cases {
        for v in valid {
            assert!(field(name, v.clone()), "{name}: {v}");
        }
        for v in invalid {
            assert!(!field(name, v.clone()), "{name}: {v}");
        }
    }
}

/// A deprecated inline item is a deprecated type, and identical deprecated items keep a declaration each.
#[test]
#[expect(deprecated, reason = "the items are deprecated in the description")]
fn deprecated_inline_items_keep_their_own_declaration() {
    let labels = json!([{"width": 4}]);
    let returns: types::ReturnLabels = serde_json::from_value(labels.clone()).unwrap();
    let shipping: types::ShippingLabels = serde_json::from_value(labels).unwrap();
    let _: (&types::ReturnLabelsItem, &types::ShippingLabelsItem) = (&returns[0], &shipping[0]);
}

fn decodes<T: serde::de::DeserializeOwned>(v: &serde_json::Value) -> bool {
    serde_json::from_value::<T>(v.clone()).is_ok()
}

/// A case of a table: what it shows, how a value decodes, values that decode and values that do not.
type Case = (&'static str, fn(&serde_json::Value) -> bool, Vec<serde_json::Value>, Vec<serde_json::Value>);

fn each_case_holds<const N: usize>(cases: [Case; N]) {
    for (case, decode, valid, invalid) in cases {
        for v in valid {
            assert!(decode(&v), "{case}: {v}");
        }
        for v in invalid {
            assert!(!decode(&v), "{case}: {v}");
        }
    }
}

/// Conditionals, unions and `contains` keep every limit around them: each case decodes a valid and an invalid value.
#[test]
fn limits_around_conditionals_and_unions_hold() {
    each_case_holds([
        (
            "contains up to maxContains",
            decodes::<types::Badged>,
            vec![json!({"tags": ["vip", "new"]})],
            vec![json!({"tags": ["vip", "vip"]}), json!({"tags": ["new"]})],
        ),
        (
            "then beside the base",
            decodes::<types::Contact>,
            vec![json!({"kind": "person", "name": "Ann"}), json!({"kind": "shop", "name": "Ann", "x": 1})],
            vec![
                json!({"kind": "person", "name": ""}),
                json!({"kind": "person", "name": "Annabel"}),
                json!({"kind": "person", "name": "Ann", "x": 1}),
            ],
        ),
        (
            "keywords beside oneOf",
            decodes::<types::Offer>,
            vec![json!({"kind": "a", "x": 1})],
            vec![json!({"kind": "a", "x": 1, "m": 1, "n": 2})],
        ),
        (
            "a nested then",
            decodes::<types::Basket>,
            vec![json!({"list": ["a", "b"]}), json!({"list": ["a"]})],
            vec![json!({"list": ["b"]}), json!({"list": ["a", "c"]})],
        ),
        ("a closed struct", decodes::<types::Lockbox>, vec![json!({"a": "x"})], vec![json!({"a": "x", "b": 1})]),
        (
            "items beside allOf",
            decodes::<types::Mixed>,
            vec![json!({"list": [5, 6]})],
            vec![json!({"list": [4]}), json!({"list": [3]})],
        ),
        (
            "additionalProperties beside allOf",
            decodes::<types::Mixed>,
            vec![json!({"bag": {"foo": true, "bar": false}})],
            vec![json!({"bag": {"foo": 1}})],
        ),
    ]);
}

/// Defaults, `dependencies`, keywords beside an `allOf`, patterns and enums of values that no Rust type holds.
#[test]
fn keywords_around_objects_and_enums_hold() {
    each_case_holds([
        (
            "draft 7 dependencies",
            decodes::<types::Wallet>,
            vec![json!({}), json!({"card": "4", "cvc": "1"})],
            vec![json!({"card": "4"}), json!({"cvc": "1"})],
        ),
        (
            "patternProperties beside allOf",
            decodes::<types::Ordered>,
            vec![json!({"sku": "a", "name": "b", "x1": 1, "y": "c"})],
            vec![json!({"sku": "a", "name": "b", "x1": "c"})],
        ),
        (
            "unevaluatedProperties beside allOf",
            decodes::<types::Sealed>,
            vec![json!({"sku": "a", "name": "b"})],
            vec![json!({"sku": "a", "name": "b", "z": 1})],
        ),
        (
            "a member's patterns judge the names",
            decodes::<types::Scores>,
            vec![json!({"ab": 1, "AB": "c"})],
            vec![json!({"ab": "c"}), json!({"AB": 1})],
        ),
        (
            "additionalProperties beside patterns",
            decodes::<types::Labels>,
            vec![json!({"tags": {"x_a": "b", "n": 1}})],
            vec![json!({"tags": {"x_a": 1}}), json!({"tags": {"n": "b"}})],
        ),
        (
            "enums",
            decodes::<types::Allowed>,
            vec![json!({"objects": {"a": 1}, "mixed": 1, "nulls": null, "letters": null, "numbers": 2})],
            vec![
                json!({"objects": {"a": 2}}),
                json!({"mixed": 2}),
                json!({"mixed": "b"}),
                json!({"nulls": "a"}),
                json!({"letters": "b"}),
                json!({"numbers": 3}),
            ],
        ),
        (
            "a union beside a member's allOf",
            decodes::<types::Wrapped>,
            vec![json!({"id": "1", "b": "x"}), json!({"c": 1})],
            vec![json!({"id": "1"})],
        ),
    ]);
}

/// A branch whose struct leaves its tag out encodes with the tag put in, so the value decodes as the same branch.
#[test]
fn a_union_writes_the_tag_its_branch_leaves_out() {
    let note: types::Note = serde_json::from_value(json!({"text": "hi"})).unwrap();
    let written = serde_json::to_value(&note).unwrap();
    assert_eq!(written["kind"], "text", "{written}");
    let read = serde_json::from_value::<types::Note>(written).unwrap();
    assert!(matches!(read, types::Note::TextNote(_)), "{read:?}");
}

/// A nullable property with a default (`public`, default `false`) is the default until it is set, and `None` once it
/// is set to `None`.
#[test]
fn a_builder_tells_an_unset_default_from_a_null() {
    let unset = types::builders::ImageNote { url: "https://x" }.build().unwrap();
    assert_eq!(unset.public, Some(false));
    let null = types::builders::ImageNote { url: "https://x" }.public(None).build().unwrap();
    assert_eq!(null.public, None);
    let set = types::builders::ImageNote { url: "https://x" }.public(Some(true)).build().unwrap();
    assert_eq!(set.public, Some(true));
}

/// A required property that may be `null` is set to `None` or to a value: the literal compiles only with one of them.
#[test]
fn a_required_nullable_value_is_set_to_none_or_a_value() {
    let unknown = types::builders::Restock { sku: "acacia", due: None }.build();
    assert_eq!(unknown.due, None);
    let known = types::builders::Restock { due: "2027-01-04".to_owned(), sku: "acacia" }.build();
    assert_eq!(known.due.as_deref(), Some("2027-01-04"));
}

/// The properties `from` and `into` do not hide the traits that their builder calls.
#[test]
fn a_builder_has_properties_called_as_its_traits() {
    let moved = types::builders::ShelfMove { from: "A1", into: "B2" }.jars(12).build();
    assert_eq!((moved.from.as_str(), moved.into.as_str(), moved.jars), ("A1", "B2", Some(12)));
    let period = types::builders::SalesPeriod { shop: "north" }.from("2027-01-01").into("2027-02-01").build();
    assert_eq!((period.from.as_deref(), period.into.as_deref()), (Some("2027-01-01"), Some("2027-02-01")));
}

/// `Paged.limit` has the keywords of `Quantity`: it accepts and refuses the same values.
#[test]
fn an_alias_checks_as_the_type_it_aliases() {
    for value in [-1, 0, 100, 101, i64::MAX] {
        let limit = types::PagedLimit::try_from(value).map_err(|e| e.to_string());
        let quantity = types::Quantity::try_from(value).map_err(|e| e.to_string());
        assert_eq!(limit.is_ok(), quantity.is_ok(), "{value}");
        assert_eq!(limit.err(), quantity.err(), "{value}");
    }
    assert!(types::PagedLimit::try_from(101).is_err());
}

/// A read-only `default` and one that breaks its schema are not filled in.
#[test]
fn defaults_that_no_request_could_send_stay_unset() {
    let stocked: types::Stocked = serde_json::from_value(json!({})).unwrap();
    assert_eq!(stocked.count, None);
    let paged: types::Paged = serde_json::from_value(json!({})).unwrap();
    assert_eq!(paged.limit, None);
}

/// `anyOf` has no order, and branches that pin one `kind` are told apart by their shapes.
#[test]
fn a_union_picks_its_branch_by_the_value() {
    let uuid = json!("4f1c2a9e-8b7d-4c3e-9f0a-1b2c3d4e5f60");
    for value in [json!({"a": "x", "b": "y"}), uuid, json!("x"), json!({"b": "y"})] {
        let lookup: types::Lookup = serde_json::from_value(value.clone()).unwrap();
        let flipped: types::LookupFlipped = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(format!("{lookup:?}"), format!("{flipped:?}"), "{value}");
    }
    let batch: types::Candles = serde_json::from_value(json!({"kind": "candle", "batch": "7"})).unwrap();
    assert!(matches!(batch, types::Candles::Object1(_)), "{batch:?}");
    let serial: types::Candles = serde_json::from_value(json!({"kind": "candle", "serial": "7"})).unwrap();
    assert!(matches!(serial, types::Candles::Object2(_)), "{serial:?}");
}

/// A discriminator without a mapping reads the `enum` of each inline branch, and a value that no branch takes fails.
#[test]
fn a_discriminator_without_mapping_picks_an_inline_branch() {
    let count: types::Calculation = serde_json::from_value(json!({"operator": "count"})).unwrap();
    assert!(matches!(count.into_inner(), types::CalculationVariants::CountOrCount(_)));
    let max: types::Calculation = serde_json::from_value(json!({"operator": "max", "key": "price"})).unwrap();
    assert!(matches!(max.into_inner(), types::CalculationVariants::MaxOrMin(_)));
    assert!(serde_json::from_value::<types::Calculation>(json!({"operator": "max"})).is_err());
}

/// A value that no branch of a union takes points where inside it the first branch that fits fails.
#[test]
fn a_union_error_points_inside_the_branch() {
    let err =
        json_decode::<types::Consignment, _>(Some(200), br#"{"shipping": {"carrier": "Parcelforce"}}"#).unwrap_err();
    assert!(matches!(&err, api::ClientError::Decode { pointer, .. } if pointer == "/shipping/carrier"), "{err:?}");
}

/// An integer is a number too: the number branch gets an integer that the integer branch refuses, and an error points
/// at the property.
#[test]
fn an_integer_tries_the_number_branch() {
    for (value, one) in [(3600, false), (1, true)] {
        let lifetime: types::Lifetime = serde_json::from_value(json!(value)).unwrap();
        assert_eq!(matches!(lifetime, types::Lifetime::Integer1(_)), one, "{value}");
    }
    let err = json_decode::<types::Lease, _>(Some(200), br#"{"ttl": 5}"#).unwrap_err();
    assert!(matches!(&err, api::ClientError::Decode { pointer, .. } if pointer == "/ttl"), "{err:?}");
}

/// Each streamed item has its `uri` text checked before the library parses it: a space is no URI, though `url` would
/// encode it.
#[tokio::test]
async fn a_streamed_item_has_its_format_checked() {
    let client = api::Client::new(
        "",
        support::loopback(|_req: api::Request| async move {
            let mut resp = new_response(StatusCode::OK);
            resp.headers_mut().insert("content-type", HeaderValue::from_static("application/jsonl"));
            *resp.body_mut() = Body::from(b"\"https://example.com/a\"\n\"https://example.com/a b\"\n".to_vec());
            resp
        }),
    );
    let streamed = client
        .unwrap()
        .stream_product_links(ops::stream_product_links::builders::Params { category: "honey" })
        .await
        .unwrap();
    let Streamed::Stream(mut links) = streamed else { panic!("the answer is the stream") };
    assert_eq!(links.recv().await.unwrap().unwrap().as_str(), "https://example.com/a");
    assert!(links.recv().await.unwrap().is_err());
}

/// Checks that apply to a value as a whole: the first item of a union's array and the text of an untyped value.
#[test]
fn whole_value_checks_refuse_what_they_say() {
    use serde_json::from_value;
    assert!(from_value::<types::OrderTag>(json!([1, "a"])).is_ok());
    assert!(from_value::<types::OrderTag>(json!(["a"])).is_err(), "a first item that is no integer");
    assert!(from_value::<types::LooseCode>(json!("Amber")).is_ok());
    assert!(from_value::<types::LooseCode>(json!("Blue")).is_err(), "a text that does not match");
}

/// A bound past every integer type leaves no value, and says so.
#[test]
fn a_bound_past_the_type_leaves_no_value() {
    let none = serde_json::from_value::<types::ImpossibleRank>(json!(i64::MIN)).expect_err("no value");
    assert!(none.to_string().contains("leaves no value of this integer type"), "{none}");
}

/// `minLength` and `pattern` of base64 bytes judge the JSON text they decode from.
#[test]
fn base64_bytes_check_their_text() {
    let scan = |text: &str| serde_json::from_value::<types::ScanImage>(json!(text));
    assert!(scan("QUJD").is_ok());
    assert!(scan("").is_err(), "minLength 4");
    assert!(scan("aGk=").is_err(), "pattern ^[A-Z]");
}

/// `maxProperties` of a struct counts its required properties too.
#[test]
fn max_properties_counts_required_ones() {
    let tag = |v: serde_json::Value| serde_json::from_value::<types::ProductTag>(v);
    assert!(tag(json!({"sku": "ACA-0042"})).is_ok());
    assert!(tag(json!({"sku": "ACA-0042", "note": "gift"})).is_err());
}

/// The bounds of an integer type are exact: a fraction rounds inward, and `multipleOf` past the largest value still
/// takes the smallest.
#[test]
fn integer_bounds_are_exact_at_the_ends_of_the_type() {
    fn decodes<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<(), serde_json::Error> {
        serde_json::from_value::<T>(v).map(drop)
    }
    assert!(decodes::<types::SmallQuantity>(json!(1)).is_ok());
    assert!(decodes::<types::SmallQuantity>(json!(2)).is_err(), "maximum 1.5 is 1");
    assert!(decodes::<types::LedgerStep>(json!(i32::MIN)).is_ok());
    assert!(decodes::<types::LedgerStep>(json!(1)).is_err());
}

/// An item that a branch evaluates is no unevaluated item, past `prefixItems` too.
#[test]
fn items_that_a_branch_evaluates_are_evaluated() {
    let batch = |v: serde_json::Value| serde_json::from_value::<types::OrderLineBatch>(v);
    assert!(batch(json!(["ACA-0042", "ACA-0043"])).is_ok());
    assert!(batch(json!(["ACA-0042", 7])).is_err());
}

/// A `oneOf` beside `patternProperties` and `additionalProperties: false` takes a name that a pattern allows and refuses
/// any other undeclared name.
#[test]
fn a_one_of_beside_pattern_properties_takes_the_names_a_pattern_allows() {
    let label = json!({"path": "labels/parcel.xml", "x-note": "printed at the warehouse"});
    let decoded: types::LabelTemplate = serde_json::from_value(label.clone()).unwrap();
    assert_eq!(serde_json::to_value(&decoded).unwrap(), label);
    let undeclared = json!({"template": "{{order}}", "note": "printed at the warehouse"});
    assert!(serde_json::from_value::<types::LabelTemplate>(undeclared).is_err(), "`note` matches no pattern");
}

/// A negative or fractional `const` decodes its own value, and a schema that refers to itself decodes as deep as the
/// value goes.
#[test]
fn constants_and_self_references_decode_their_values() {
    assert!(serde_json::from_value::<types::MinusOne>(json!(-1)).is_ok());
    assert!(serde_json::from_value::<types::MinusOne>(json!(0)).is_err());
    assert!(serde_json::from_value::<types::HalfStep>(json!(1.5)).is_ok());
    assert!(serde_json::from_value::<types::HalfStep>(json!(0)).is_err());
    let tree: types::CategoryTree = serde_json::from_value(json!([[], [[]]])).unwrap();
    assert_eq!(serde_json::to_value(&tree).unwrap(), json!([[], [[]]]));
}

/// A `$ref` with a sibling that refers back to its own schema decodes as deep as the value goes, and each level keeps
/// the checks of the schema.
#[test]
fn a_ref_with_a_sibling_refers_back_to_itself() {
    let chain = |innermost: serde_json::Value| {
        (1..60).fold(innermost, |otherwise, price| json!({"price": price, "otherwise": otherwise}))
    };
    let rules = chain(json!({"price": 0}));
    let rule: types::PriceRule = serde_json::from_value(rules.clone()).unwrap();
    assert_eq!(serde_json::to_value(&rule).unwrap(), rules);
    assert!(
        serde_json::from_value::<types::PriceRule>(chain(json!({}))).is_err(),
        "`price` is required at every level"
    );
}

/// The length of a format's text is checked where its library is off.
#[test]
fn the_length_of_a_formatted_text_is_checked() {
    let id = "8f14e45f-ceea-467a-9575-2c0e1b2f2a1b";
    assert!(serde_json::from_value::<types::ReceiptId>(json!(id)).is_ok());
    assert!(serde_json::from_value::<types::ReceiptId>(json!(format!("{id}-0"))).is_err(), "maxLength 36");
    assert!(serde_json::from_value::<types::OrderRef>(json!(id)).is_ok());
    let nil = "00000000-0000-0000-0000-000000000000";
    assert!(serde_json::from_value::<types::OrderRef>(json!(nil)).is_err(), "not the nil UUID");
}

/// Each property left out takes its default, a struct one with its own defaults filled in.
#[test]
fn left_out_properties_take_their_defaults() {
    let slip: types::PackingSlip = serde_json::from_value(json!({})).unwrap();
    let expected = json!({
        "copies": 5,
        "size": 20,
        "shelf": {"row": 3, "bin": 1, "kind": "shelf"},
        "limits": {"weight": 2},
        "labels": {"gift": "yes"},
    });
    assert_eq!(serde_json::to_value(&slip).unwrap(), expected);
}

/// Without `prefixItems`, `contains` or a branch, every item is unevaluated and meets `unevaluatedItems`.
#[test]
fn unevaluated_items_check_every_item_when_none_is_evaluated() {
    assert!(serde_json::from_value::<types::LooseCounts>(json!([1, 2])).is_ok());
    assert!(serde_json::from_value::<types::LooseCounts>(json!([1, "a"])).is_err());
}

/// A `minLength` beside a `$ref` to a nullable text checks the text and lets `null` through.
#[test]
fn a_check_beside_a_nullable_reference_checks_its_text() {
    let label = |v: serde_json::Value| serde_json::from_value::<types::ShelfLabel>(json!({ "sku": v }));
    assert!(label(json!("AB")).is_ok());
    assert!(label(json!(null)).is_ok());
    assert!(label(json!("A")).is_err(), "minLength 2");
}

/// A bound at an end of an integer type leaves the one value there.
#[test]
fn a_bound_at_the_end_of_the_type_leaves_one_value() {
    assert!(types::TopRank::new(i32::MAX).is_some());
    assert!(types::TopRank::new(0).is_none());
    assert!(types::BottomRank::new(i32::MIN).is_some());
    assert!(types::BottomRank::new(0).is_none());
}

/// The object of a schema without `type` is boxed when it is far larger than `Other`, and decodes as before.
#[test]
fn the_large_object_of_a_schema_without_a_type_is_boxed() {
    assert!(size_of::<types::StockCard>() < size_of::<types::StockCardObject>());
    let object = json!({"sku": "A-1", "notes": "fragile"});
    let card: types::StockCard = serde_json::from_value(object.clone()).unwrap();
    assert!(matches!(&card, types::StockCard::Object(card) if card.sku.as_deref() == Some("A-1")));
    assert_eq!(serde_json::to_value(&card).unwrap(), object);
    assert!(matches!(serde_json::from_value(json!(7)).unwrap(), types::StockCard::Other(_)));
}
