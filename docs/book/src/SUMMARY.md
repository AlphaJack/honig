# Summary

[Introduction](introduction.md)

# Tutorial

- [Getting started](getting-started.md)
- [Write the server](tutorial-server.md)
- [Use the client](tutorial-client.md)
- [Change the API](tutorial-change.md)

# Examples

- [Build values of the generated types](types.md)
  - [Reject an invalid value when you parse it](types-checked.md)
  - [Parse mail addresses, decimals and dates](types-formats.md)
  - [Match on a oneOf or an anyOf](types-unions.md)
- [Call an API with the generated client](client.md)
  - [Sign in a command line tool with the device flow](client-oauth.md)
  - [Retry and cache the requests of a client](client-retries.md)
- [Write a handler](server.md)
  - [Check who sent a request](authentication.md)
  - [Send files and streams that never fit in memory](streams.md)
  - [Give your API one error format](server-errors.md)
  - [Add a timeout, a rate limit and CORS](layers.md)
- [Plug in your HTTP library](adapters.md)
- [Serve a web app on another site, behind a proxy](deploy.md)
- [Record each request and trace it across services](observability.md)
- [Sign in with a session cookie](login.md)
- [Sign in with OAuth2](authorization-code.md)
- [Send and receive a callback](callbacks.md)
- [Chat over a WebSocket](websocket.md)
- [Run the client in the browser](browser.md)
- [Fetch a list page by page](pagination.md)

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
- [OpenAPI upgrades](upgrading.md)
- [AsyncAPI](asyncapi.md)
- [Troubleshooting](troubleshooting.md)
