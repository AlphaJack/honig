<!-- Generated from honig/src/server/service.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

A request passes these steps in order. A step that refuses the request ends it. From step 2 on, a refusal goes
out through `error_response`:

1. Outer layers. The layers that you add around the server run on every request, also for an unknown path.
   A refusal of such a layer has the body that the layer writes.
2. Routing. The server matches the path and the method to an operation. It refuses an undeclared path with
   404 and an undeclared method with 405. A `HEAD` uses the `GET` of its path and gets its headers without the
   body.
3. Credentials. The server calls the `verify_` method of the `Api` for each scheme in the `security` of the
   operation. It refuses with 401 when no requirement is present or a credential is not valid, and with 403 when
   a scope is missing. The alternative that passed is a `SatisfiedSecurity`.
4. Operation layers. The layers of `Server::operation_layer` run in the order that you add them. The first
   one is the outermost. Each gets an `OperationRequest`: the generated `Operation`, the credentials
   (`Presents`) and the `SatisfiedSecurity` alternative. The body is not consumed yet, so a refused request never
   consumes its body. `read_body` buffers it for a layer that needs it. A layer refuses with an `ApiError`.
5. Body. The server refuses with 406 when `Accept` matches no media type of the response. It buffers the body
   up to `max_body_bytes` and refuses a larger one with 413. An operation that streams its body is not buffered.
6. Decoding. The server decodes the parameters and the body and parses each value into its type. It refuses a
   value that does not fit with 400 and a `Content-Type` that the operation does not declare with 415.
7. Handler. Your method of the `Api` runs with the decoded parameters.
8. Response. The server encodes the response of the handler and records its status on the span of the request.
   The response then passes the layers again, the innermost first.
