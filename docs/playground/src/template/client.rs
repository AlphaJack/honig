use crate::api /*ops*/;

/// Connects to the API at `addr` and calls one operation.
pub async fn call(addr: &str) -> Result<(), api::ClientError> {
    let client = connect(addr /*key_arg*/)?;
    __op__(&client).await
}

/// Connects to the API at `addr`__key_doc__.
fn connect(addr: &str /*key_param*/) -> Result<api::Client, api::ClientError> {
    Ok(api::Client::new(format!("http://{addr}__base__"), __transport__::new())? /*with_key*/)
}

/// Calls `__op__`, an example operation, and prints its success: any other response is an error.
async fn __op__(client: &api::Client) -> Result<(), api::ClientError> {
    let success = client.__op__(/*params*/).await? /*into_result*/;
    println!("{success:?}");
    Ok(())
}
