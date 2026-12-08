# Summary

[Introduction](introduction.md)

# Tutorial

- [Getting started](getting-started.md)
- [Write the server](tutorial-server.md)
- [Use the client](tutorial-client.md)
- [Change the API](tutorial-change.md)

# Examples

- [Build values of the generated types](types.md)
  - [Refuse an invalid value when you parse it](types-checked.md)
  - [Parse mail addresses, decimals and dates](types-formats.md)
  - [Match on a oneOf or an anyOf](types-unions.md)
- [Call an API with the generated client](client.md)
  - [Sign in a command line tool with the device flow](client-oauth.md)
  - [Retry and cache the requests of a client](client-retries.md)
- [See what the server answers for you](server.md)
  - [Check who sent a request](authentication.md)
  - [Send files and streams that never fit in memory](streams.md)
  - [Give your API one error format](server-errors.md)
  - [Add a timeout, a rate limit and CORS](layers.md)
- [Plug in your HTTP library](adapters.md)
- [Run the server behind a proxy](deploy.md)
- [Record each request and trace it across services](observability.md)
- [Sign in with a session cookie](recipe-login.md)
- [Sign in with OAuth2](recipe-oauth.md)
- [Send and receive a callback](recipe-callbacks.md)
- [Run the client in the browser](recipe-browser.md)
- [Read a list page by page](recipe-pagination.md)

# Reference

- [Command line](cli.md)
- [Descriptions and modules](project.md)
- [Settings](settings.md)
- [Cargo features](features.md)
- [Names](names.md)
- [Schema to type](schema-types.md)
- [Schema rules](schema-rules.md)
- [Format types](formats.md)
- [Your own types](types-custom.md)
- [Request handling](request-handling.md)
- [Server options](server-options.md)
- [Performance](performance.md)
- [Generated module](generated-module.md)
- [OpenAPI upgrades](upgrading.md)
- [Troubleshooting](troubleshooting.md)
