use crate::api::{self, operations as ops};

/// Any error of a call: a failed call, or a response that is not the success.
type Failure = Box<dyn std::error::Error + Send + Sync>;

/// Connects to the API at `addr` and calls one operation.
pub async fn run(addr: &str) -> Result<(), Failure> {
    let client = connect(addr /*key_arg*/)?;
    __op__(&client).await
}

/// Connects to the API at `addr` with the credential `key`.
fn connect(addr: &str /*key_param*/) -> Result<api::Client, api::ClientError> {
    let transport = __transport__::new(format!("http://{addr}__base__"))?;
    Ok(api::Client::new(transport) /*with_key*/)
}

/// Calls `__op__`, an example operation: its success prints the body, any other response fails.
async fn __op__(client: &api::Client) -> Result<(), Failure> {
    match client.__op__(/*params*/).await? {
        /*arms*/
    }
    Ok(())
}
