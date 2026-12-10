<!-- Generated from honig/src/server/auth.rs by src/tests/docs_pages.rs. Edit the source, not this file. -->

What a `verify_` method of the `Api` found for a credential and the scopes that the credential grants.

The `Api` has one `verify_` method and one associated type per security scheme that its operations use. It does
not compile without them.

The server does three things for each request:

1. It rejects a request without the credentials that its operation declares.
2. It calls the `verify_` method of each scheme of an alternative, at most once per request.
3. It compares the scopes that the credentials grant with the scopes that the operation needs.

The handler of each operation then gets what its `security` asks for in its `security` argument:

| The operation's `security` | The `security` argument | When no alternative passes |
|---|---|---|
| none (`security: []`) | none | the handler runs |
| an empty alternative (`[{}, {apiKey: []}]`) | its `Security`, `Anonymous` for none | `Anonymous`; 401 when a method rejected a credential |
| credentials required | its `Security` | 401; 403 when only a scope is missing |

The `Security` of an operation has one variant per alternative, with the value of each of its schemes. An
alternative of two schemes gives both values, and the handler can compare them. An operation whose only
alternative is one scheme gets the value of that scheme itself: its `Security` is that associated type.

A scheme with scopes or roles grants them as its generated scope enum. The server compares the scopes with the requirement of the operation and answers `403` when one is missing. A
bearer token also gets `WWW-Authenticate: Bearer error="insufficient_scope"` with the scopes required (RFC 6750).
Other schemes get no challenge.
