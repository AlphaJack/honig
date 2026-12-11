//! Server URLs: templates, variables and the base path of an operation.

/// A server variable: (name, default, allowed values). Empty allowed values mean any.
pub type ServerVar = (&'static str, &'static str, &'static [&'static str]);

/// A server of the description: its URL template, its name and its variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerUrl {
    /// The URL, with `{variable}` in place of each variable.
    pub template: &'static str,
    /// The name that the description gives the server.
    pub name: Option<&'static str>,
    /// The variables of the template.
    pub variables: &'static [ServerVar],
}

impl ServerUrl {
    /// Creates the server that a description declares. Generated code builds `SERVERS` with it.
    #[doc(hidden)]
    #[must_use]
    pub const fn new(template: &'static str, name: Option<&'static str>, variables: &'static [ServerVar]) -> Self {
        Self { template, name, variables }
    }

    /// Returns the URL with `values` for its variables and the default of each other one.
    ///
    /// # Errors
    /// A value outside the `enum` of a variable, or a value for a variable that the server does not declare.
    pub fn resolve(&self, values: &[(&str, &str)]) -> Result<String, String> {
        server_url(self.template, self.variables, values)
    }
}

/// Returns `path` under the operation's first server (variables at their defaults), and how many segments of the base
/// URL's path a relative server climbs with `..`: [`crate::message::at_base`] drops them.
///
/// An absolute result bypasses the transport's base URL. A relative server is a path under the base URL: `/v2`, `v2`
/// and `./v2` all send `/orders` to `/v1/v2/orders` with the base URL `http://host/v1`, and `../v2` sends it to
/// `/v2/orders`. RFC 3986 would resolve `/v2` to `/v2/orders`, but OpenAPI resolves a relative server against the
/// location of the description, which a client does not know.
pub fn operation_path(servers: &[ServerUrl], path: String) -> (String, usize) {
    let Some(server) = servers.first() else { return (path, 0) };
    let base = server.resolve(&[]).unwrap_or_else(|_| server.template.to_owned());
    if base.contains("://") {
        return (format!("{}{path}", base.trim_end_matches('/')), 0);
    }
    let (mut segments, mut climb) = (vec![], 0);
    for segment in base.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    climb += 1;
                }
            }
            segment => segments.push(segment),
        }
    }
    if segments.is_empty() { (path, climb) } else { (format!("/{}{path}", segments.join("/")), climb) }
}

/// Expands a server URL template. `values` come first and then the default of each variable.
/// Errors: a value outside the `enum` of a variable or for an undeclared variable.
pub fn server_url(template: &str, vars: &[ServerVar], values: &[(&str, &str)]) -> Result<String, String> {
    if let Some((name, _)) = values.iter().find(|(n, _)| !vars.iter().any(|(v, ..)| v == n)) {
        return Err(format!("server variable `{name}` is not declared"));
    }
    let mut chosen = Vec::with_capacity(vars.len());
    for (name, default, allowed) in vars {
        let value = values.iter().find(|(n, _)| n == name).map_or(*default, |(_, v)| *v);
        if !allowed.is_empty() && !allowed.contains(&value) {
            return Err(format!("`{value}` is not an allowed value of server variable `{name}`"));
        }
        chosen.push((*name, value));
    }
    // One pass over the template: a value that contains `{name}` stays as it is.
    let mut url = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        url.push_str(before);
        let found =
            after.split_once('}').and_then(|(name, next)| Some((chosen.iter().find(|(n, _)| *n == name)?.1, next)));
        match found {
            Some((value, next)) => {
                url.push_str(value);
                rest = next;
            }
            None => {
                url.push('{');
                rest = after;
            }
        }
    }
    url.push_str(rest);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VARS: &[ServerVar] = &[("region", "eu", &["eu", "us"]), ("port", "443", &[])];
    const URL: &str = "https://{region}.api.example:{port}/v1";

    #[test]
    fn variables_take_their_value_else_their_default() {
        assert_eq!(server_url(URL, VARS, &[]).as_deref(), Ok("https://eu.api.example:443/v1"));
        assert_eq!(
            server_url(URL, VARS, &[("region", "us"), ("port", "8443")]).as_deref(),
            Ok("https://us.api.example:8443/v1")
        );
    }

    #[test]
    fn a_value_that_contains_a_variable_is_not_expanded_again() {
        let vars: &[ServerVar] = &[("region", "eu", &[]), ("port", "443", &[])];
        let url = server_url("https://{region}:{port}", vars, &[("region", "{port}")]);
        assert_eq!(url.as_deref(), Ok("https://{port}:443"));
    }

    #[test]
    fn a_value_outside_the_enum_or_an_undeclared_variable_is_an_error() {
        assert_eq!(
            server_url(URL, VARS, &[("region", "ap")]),
            Err("`ap` is not an allowed value of server variable `region`".to_owned())
        );
        assert_eq!(server_url(URL, VARS, &[("zone", "a")]), Err("server variable `zone` is not declared".to_owned()));
    }

    const fn server(template: &'static str, variables: &'static [ServerVar]) -> ServerUrl {
        ServerUrl { template, name: None, variables }
    }

    #[test]
    fn an_operation_path_goes_under_the_first_server() {
        assert_eq!(
            operation_path(&[server(URL, VARS), server("https://other.example", &[])], "/orders".to_owned()).0,
            "https://eu.api.example:443/v1/orders"
        );
        assert_eq!(
            operation_path(&[server("https://api.example/", &[])], "/orders".to_owned()).0,
            "https://api.example/orders",
            "one `/` between"
        );
        assert_eq!(operation_path(&[], "/orders".to_owned()).0, "/orders", "no server: the path alone");
    }

    #[test]
    fn a_relative_server_is_a_path_under_the_base_url() {
        for template in ["/v2", "v2", "./v2", "v2/", "./"] {
            let want = if template == "./" { "/orders" } else { "/v2/orders" };
            assert_eq!(
                operation_path(&[server(template, &[])], "/orders".to_owned()),
                (want.to_owned(), 0),
                "{template}"
            );
        }
    }

    /// `..` climbs out of the base URL's path, and climbs no higher than its root.
    #[test]
    fn a_dot_dot_server_climbs_out_of_the_base_url() {
        let sent = |template: &'static str, base_url: &str| {
            let (path, climb) = operation_path(&[server(template, &[])], "/orders".to_owned());
            let mut req = crate::message::new_request("GET", path, vec![]).unwrap();
            crate::message::at_base(&mut req, base_url, climb).unwrap();
            req.uri().to_string()
        };
        assert_eq!(sent("../v2", "http://host/api/v1"), "http://host/api/v2/orders");
        assert_eq!(sent("../../v2", "http://host/api/v1"), "http://host/v2/orders");
        assert_eq!(sent("./../v2/", "http://host/v1"), "http://host/v2/orders");
        assert_eq!(sent("v2/../v3", "http://host/v1"), "http://host/v1/v3/orders");
        assert_eq!(sent("../../../v2", "http://host/v1"), "http://host/v2/orders");
        assert_eq!(sent("..", "/api/v1"), "/api/orders");
    }

    #[test]
    fn a_server_resolves_its_own_variables() {
        assert_eq!(server(URL, VARS).resolve(&[("region", "us")]).as_deref(), Ok("https://us.api.example:443/v1"));
    }
}
