# Changelog

## [0.0.9](https://github.com/AlphaJack/honig/compare/v0.0.8...v0.0.9) - 2026-12-23

### Added

- **Breaking:** Build a generated value from a struct literal of its required properties ([#1736](https://github.com/AlphaJack/honig/pull/1736))

#### Generator

- **Breaking:** Read the status code and headers of the http binding of an AsyncAPI message ([#1651](https://github.com/AlphaJack/honig/pull/1651))

### Fixed

- **Breaking:** Refuse a pattern that Unicode mode refuses in every version ([#1788](https://github.com/AlphaJack/honig/pull/1788))
- **Breaking:** Refuse a regular expression that Unicode mode refuses ([#1778](https://github.com/AlphaJack/honig/pull/1778))

#### Runtime

- Refuse JSON that is not UTF-8 or that `Other` cannot store ([#1729](https://github.com/AlphaJack/honig/pull/1729))
- Refuse a multipart boundary that RFC 2046 does not allow ([#1793](https://github.com/AlphaJack/honig/pull/1793))
- End a streamed multipart response that breaks off after one error ([#1794](https://github.com/AlphaJack/honig/pull/1794))
- Send an API key that is also a parameter once ([#1776](https://github.com/AlphaJack/honig/pull/1776))
- Merge the objects that branches of an `anyOf` share ([#1765](https://github.com/AlphaJack/honig/pull/1765))
- Check a value nested in a buffered one with every member it has ([#1706](https://github.com/AlphaJack/honig/pull/1706))
- Refuse a number that JSON cannot write in a text body and a WebSocket request ([#1690](https://github.com/AlphaJack/honig/pull/1690))
- Export MaybeSync beside MaybeSend ([#1655](https://github.com/AlphaJack/honig/pull/1655))
- Export Presented, which presented() returns ([#1645](https://github.com/AlphaJack/honig/pull/1645))
- Keep every digit of a decimal in a JSON body with simd ([#1606](https://github.com/AlphaJack/honig/pull/1606))
- Decode a whole float in the free-form JSON of a union as an integer with simd ([#1604](https://github.com/AlphaJack/honig/pull/1604))
- Pass the end and length of a request body through HyperUpgrades ([#1601](https://github.com/AlphaJack/honig/pull/1601))

#### Generator

- **Breaking:** Box every object of a union, and a response body only above 32 KiB ([#1795](https://github.com/AlphaJack/honig/pull/1795))
- **Breaking:** Box a union variant by its size in memory ([#1790](https://github.com/AlphaJack/honig/pull/1790))
- **Breaking:** Refuse an invalid regex in an overlay ([#1791](https://github.com/AlphaJack/honig/pull/1791))
- **Breaking:** Generate a field for a required property that `properties` does not declare ([#1779](https://github.com/AlphaJack/honig/pull/1779))
- **Breaking:** Check the keywords of the values of a map ([#1774](https://github.com/AlphaJack/honig/pull/1774))
- **Breaking:** Leave out a key of `content` that is no media type ([#1769](https://github.com/AlphaJack/honig/pull/1769))
- **Breaking:** Check the length and pattern of base64 text in a list or map ([#1762](https://github.com/AlphaJack/honig/pull/1762))
- **Breaking:** Box the large object of a schema without a type ([#1743](https://github.com/AlphaJack/honig/pull/1743))
- **Breaking:** Take the names that `patternProperties` allows in each branch of a `oneOf` beside it ([#1704](https://github.com/AlphaJack/honig/pull/1704))
- **Breaking:** Make a `$ref` with siblings that meets its own schema again refer to the type being built ([#1702](https://github.com/AlphaJack/honig/pull/1702))
- **Breaking:** Ignore the keywords beside `$ref` in a JSON Schema draft 6 or 7 schema ([#1701](https://github.com/AlphaJack/honig/pull/1701))
- **Breaking:** Leave out an AsyncAPI HTTP send whose method makes a request ([#1657](https://github.com/AlphaJack/honig/pull/1657))
- **Breaking:** Give each scheme of a security alternative its own field ([#1613](https://github.com/AlphaJack/honig/pull/1613))
- **Breaking:** Return &str and &[T] from the getter of a property that every union branch has ([#1612](https://github.com/AlphaJack/honig/pull/1612))
- Group the lint allows of generated code by cause ([#1792](https://github.com/AlphaJack/honig/pull/1792))
- Generate code without a clippy warning for its names, numbers and imports ([#1777](https://github.com/AlphaJack/honig/pull/1777))
- Accept Swagger 2.0 paths that differ only in a variable name ([#1785](https://github.com/AlphaJack/honig/pull/1785))
- Warn about a server default outside its `enum` in OpenAPI 3.0 ([#1783](https://github.com/AlphaJack/honig/pull/1783))
- Accept any component name in Swagger 2.0 ([#1781](https://github.com/AlphaJack/honig/pull/1781))
- Number an operation called like a method of the client or server ([#1770](https://github.com/AlphaJack/honig/pull/1770))
- Compare the branches of a union by the type behind each alias ([#1773](https://github.com/AlphaJack/honig/pull/1773))
- Indent the lines of a list item under a wide marker ([#1772](https://github.com/AlphaJack/honig/pull/1772))
- Allow clippy::unnecessary_wraps in a generated module that is not public ([#1771](https://github.com/AlphaJack/honig/pull/1771))
- Allow the clippy lints on method names in generated code ([#1761](https://github.com/AlphaJack/honig/pull/1761))
- Allow clippy::needless_pass_by_value in generated code ([#1758](https://github.com/AlphaJack/honig/pull/1758))
- Accept a body whose `anyOf` branches match together ([#1768](https://github.com/AlphaJack/honig/pull/1768))
- Share one match arm between union variants of one type ([#1757](https://github.com/AlphaJack/honig/pull/1757))
- Read inline code in three backticks as text, not as a code block ([#1763](https://github.com/AlphaJack/honig/pull/1763))
- Leave out a media type with an empty name ([#1764](https://github.com/AlphaJack/honig/pull/1764))
- Number a parameter called like a field of `Params` ([#1767](https://github.com/AlphaJack/honig/pull/1767))
- Allow clippy::result_large_err in generated code ([#1748](https://github.com/AlphaJack/honig/pull/1748))
- Allow clippy::should_implement_trait in generated code ([#1747](https://github.com/AlphaJack/honig/pull/1747))
- Allow clippy::doc_link_with_quotes in generated code ([#1746](https://github.com/AlphaJack/honig/pull/1746))
- Import only the operations and scope enums that the generated code uses ([#1742](https://github.com/AlphaJack/honig/pull/1742))
- Allow clippy::similar_names in generated code ([#1741](https://github.com/AlphaJack/honig/pull/1741))
- Decode a JSON query string as JSON ([#1728](https://github.com/AlphaJack/honig/pull/1728))
- Start a default that allocates only when the builder needs it ([#1715](https://github.com/AlphaJack/honig/pull/1715))
- Keep the description, tags and externalDocs of an AsyncAPI HTTP operation ([#1667](https://github.com/AlphaJack/honig/pull/1667))
- Warn when the HTTP servers of an AsyncAPI channel list different security ([#1658](https://github.com/AlphaJack/honig/pull/1658))
- Accept a boolean additionalProperties in the query and headers of an AsyncAPI binding ([#1656](https://github.com/AlphaJack/honig/pull/1656))
- Allow clippy's enum_variant_names where variants share a word ([#1610](https://github.com/AlphaJack/honig/pull/1610))

#### CLI

- Report in `validate` the errors that stop `generate` for Swagger 2.0 ([#1789](https://github.com/AlphaJack/honig/pull/1789))

### Optimized

#### Runtime

- Check a value in one pass and write no error text for a value that is only tried ([#1731](https://github.com/AlphaJack/honig/pull/1731))
- Escape XML text only where a SIMD scan finds a character to escape ([#1756](https://github.com/AlphaJack/honig/pull/1756))
- Write the names of JSON fields without escaping them again ([#1754](https://github.com/AlphaJack/honig/pull/1754))
- Look up bytes in a table to percent-encode text and check URIs ([#1745](https://github.com/AlphaJack/honig/pull/1745))
- Decode an object in a form field straight into its type ([#1726](https://github.com/AlphaJack/honig/pull/1726))
- Decode an event of a string or a number without a map, and copy a text body once ([#1723](https://github.com/AlphaJack/honig/pull/1723))
- Decode a Server-Sent Events item of a union straight from its data ([#1718](https://github.com/AlphaJack/honig/pull/1718))
- Try the branches of a union with an error that writes no message ([#1714](https://github.com/AlphaJack/honig/pull/1714))
- Decode a JSON part of a multipart body straight into its field ([#1689](https://github.com/AlphaJack/honig/pull/1689))
- Read a correlated WebSocket message in one pass ([#1713](https://github.com/AlphaJack/honig/pull/1713))
- Decode and encode a correlated WebSocket message without a Value tree ([#1685](https://github.com/AlphaJack/honig/pull/1685))
- Write an event of a Server-Sent Events stream field by field without a Value tree ([#1687](https://github.com/AlphaJack/honig/pull/1687))
- Write the tag of a union branch while encoding the branch ([#1684](https://github.com/AlphaJack/honig/pull/1684))
- Borrow the headers and name of a multipart part from the body ([#1686](https://github.com/AlphaJack/honig/pull/1686))
- Decode JSON with sonic-rs only where its SIMD is compiled in ([#1694](https://github.com/AlphaJack/honig/pull/1694))
- Build jiff with perf-inline ([#1697](https://github.com/AlphaJack/honig/pull/1697))
- Read no clock when a waiting sleep is polled before any timer fired ([#1615](https://github.com/AlphaJack/honig/pull/1615))
- Look up Accept and Content-Length once and check a Host by table ([#1608](https://github.com/AlphaJack/honig/pull/1608))
- Store less in the future of each request ([#1607](https://github.com/AlphaJack/honig/pull/1607))
- Store each argument once in the futures that serve a request ([#1605](https://github.com/AlphaJack/honig/pull/1605))
- Keep a query name or value without + or % as it was sent ([#1602](https://github.com/AlphaJack/honig/pull/1602))

#### Generator

- Find the operation that defines each status enum in one pass ([#1744](https://github.com/AlphaJack/honig/pull/1744))
- Decode an array that every branch of a union has once ([#1727](https://github.com/AlphaJack/honig/pull/1727))
- Buffer a union member by member in one pass ([#1693](https://github.com/AlphaJack/honig/pull/1693))
- Decode a union whose branches differ by JSON kind in one pass ([#1681](https://github.com/AlphaJack/honig/pull/1681))

### Changed

- **Breaking:** Remove ClientAddr, client_addr and the axum feature ([#1643](https://github.com/AlphaJack/honig/pull/1643))
- **Breaking:** Rename SatisfiedSecurity to SecurityRequirement ([#1637](https://github.com/AlphaJack/honig/pull/1637))
- **Breaking:** Rename ByteStream::is_some to is_present ([#1638](https://github.com/AlphaJack/honig/pull/1638))
- **Breaking:** Rename media to media_type in Blob, Binary, the errors and the generated Params ([#1635](https://github.com/AlphaJack/honig/pull/1635))

#### Runtime

- **Breaking:** Rename the close codes after the IANA registry of RFC 6455 ([#1641](https://github.com/AlphaJack/honig/pull/1641))
- **Breaking:** Rename Pending to BoxFuture ([#1629](https://github.com/AlphaJack/honig/pull/1629))
- **Breaking:** Move HyperUpgrades to websocket::hyper::Handoff, as an upgraded connection is handed off ([#1625](https://github.com/AlphaJack/honig/pull/1625))
- **Breaking:** Make five methods that only the runtime calls crate-private ([#1652](https://github.com/AlphaJack/honig/pull/1652))
- **Breaking:** Remove Items::produce_events and SetCookie::is_hidden, and make Refreshing::new crate-private ([#1654](https://github.com/AlphaJack/honig/pull/1654))
- **Breaking:** Rename ItemSink to Sender ([#1633](https://github.com/AlphaJack/honig/pull/1633))
- **Breaking:** Rename Rejection::ForeignOrigin to CrossOrigin ([#1632](https://github.com/AlphaJack/honig/pull/1632))
- **Breaking:** Rename Items::heartbeat to keep_alive ([#1630](https://github.com/AlphaJack/honig/pull/1630))

## [0.0.8](https://github.com/AlphaJack/honig/compare/v0.0.7...v0.0.8) - 2026-12-17

### Added

#### Runtime

- Rename the websockets feature to websocket, after its module ([#1597](https://github.com/AlphaJack/honig/pull/1597))
- Run requests and recv at once on one WebSocket of the generated client ([#1586](https://github.com/AlphaJack/honig/pull/1586))
- Make the WebSocket client of a channel a Stream ([#1585](https://github.com/AlphaJack/honig/pull/1585))
- Keep the senders of open WebSocket connections by a key ([#1579](https://github.com/AlphaJack/honig/pull/1579))
- Close a WebSocket of the generated client with a close frame ([#1581](https://github.com/AlphaJack/honig/pull/1581))
- Limit the reconnects of a WebSocket client with max_retries and no_reconnect ([#1580](https://github.com/AlphaJack/honig/pull/1580))
- Send on a WebSocket Sender through a shared reference ([#1574](https://github.com/AlphaJack/honig/pull/1574))
- Return each reconnect of a WebSocket client from recv ([#1573](https://github.com/AlphaJack/honig/pull/1573))
- Ping a quiet WebSocket peer and end the socket once it answers no ping ([#1538](https://github.com/AlphaJack/honig/pull/1538))
- Add WebSocket sockets over any HTTP version, with no runtime of their own ([#1461](https://github.com/AlphaJack/honig/pull/1461))
- Close a WebSocket with 1011 on an ApiError from its method ([#1576](https://github.com/AlphaJack/honig/pull/1576))
- Ping a quiet WebSocket peer by default so a vanished one leaves no connection open ([#1542](https://github.com/AlphaJack/honig/pull/1542))
- Record the closes and protocol violations of a WebSocket in a span of its own ([#1489](https://github.com/AlphaJack/honig/pull/1489))
- Refuse a WebSocket handshake from a web page of another site ([#1484](https://github.com/AlphaJack/honig/pull/1484))

#### Generator

- Leave the reply-only messages out of what a WebSocket client receives ([#1583](https://github.com/AlphaJack/honig/pull/1583))
- Rename the client's WebSocket connection to the name the server gives it ([#1584](https://github.com/AlphaJack/honig/pull/1584))
- Take every message of a WebSocket client by value ([#1578](https://github.com/AlphaJack/honig/pull/1578))
- Receive the messages of a WebSocket channel in methods of Api ([#1577](https://github.com/AlphaJack/honig/pull/1577))
- Let a WebSocket handler send its reply before it closes the connection ([#1565](https://github.com/AlphaJack/honig/pull/1565))
- Send the headers of an AsyncAPI message on an HTTP channel as HTTP headers ([#1539](https://github.com/AlphaJack/honig/pull/1539))
- Decode the payload of each AsyncAPI message example in the generated tests ([#1535](https://github.com/AlphaJack/honig/pull/1535))
- Generate the HTTP channels of an AsyncAPI description as OpenAPI operations ([#1482](https://github.com/AlphaJack/honig/pull/1482))
- Upgrade AsyncAPI 1.x and 2.x documents to 3.0 ([#1483](https://github.com/AlphaJack/honig/pull/1483))
- Decode the query and headers of a WebSocket handshake into its Params ([#1481](https://github.com/AlphaJack/honig/pull/1481))
- Serve and call the WebSocket channels of AsyncAPI 3 descriptions ([#1462](https://github.com/AlphaJack/honig/pull/1462))

### Fixed

#### Runtime

- **Breaking:** Follow no redirect in the default reqwest and ureq transports ([#1598](https://github.com/AlphaJack/honig/pull/1598))
- Fail a WebSocket request whose reply carries its correlation ID but is no message of the channel ([#1559](https://github.com/AlphaJack/honig/pull/1559))
- Refuse a WebSocket handshake from a page of another scheme where the request names one ([#1587](https://github.com/AlphaJack/honig/pull/1587))
- Fail a WebSocket request whose reply carries its correlation ID but does not decode ([#1558](https://github.com/AlphaJack/honig/pull/1558))
- Refuse wasm32 for the websockets feature with a message that says why ([#1556](https://github.com/AlphaJack/honig/pull/1556))
- Refuse a WebSocket handshake that hyper upgrades without HyperUpgrades ([#1548](https://github.com/AlphaJack/honig/pull/1548))
- Count a reopened WebSocket that closes before a message as a failed attempt ([#1552](https://github.com/AlphaJack/honig/pull/1552))
- End a WebSocket whose peer never answers its close ([#1492](https://github.com/AlphaJack/honig/pull/1492))
- Answer 500 to the client error of a handler's own call ([#1496](https://github.com/AlphaJack/honig/pull/1496))
- Limit the pattern matches of WebSocket messages by the pattern time in force at the opening ([#1487](https://github.com/AlphaJack/honig/pull/1487))
- Leave the URL out of a reqwest transport error ([#1494](https://github.com/AlphaJack/honig/pull/1494))
- Open a WebSocket only for an extended CONNECT whose protocol is websocket ([#1490](https://github.com/AlphaJack/honig/pull/1490))
- Bound the HTTP body of a WebSocket handshake under hyper ([#1485](https://github.com/AlphaJack/honig/pull/1485))
- Close a client WebSocket once the messages before a reply pass the message limit ([#1486](https://github.com/AlphaJack/honig/pull/1486))
- Bound only messages by the message limit, not WebSocket control frames ([#1491](https://github.com/AlphaJack/honig/pull/1491))
- Refuse discovered metadata whose issuer is not that of its URL ([#1495](https://github.com/AlphaJack/honig/pull/1495))
- Refuse a server variable value that leaves its part of the URL ([#1493](https://github.com/AlphaJack/honig/pull/1493))
- End a WebSocket's receiving once the peer broke the protocol ([#1488](https://github.com/AlphaJack/honig/pull/1488))

#### Generator

- Generate WebSocket docs only from the description ([#1593](https://github.com/AlphaJack/honig/pull/1593))
- Follow a local $ref to a path item or callback when checking and merging security ([#1589](https://github.com/AlphaJack/honig/pull/1589))
- Check the scopes of an AsyncAPI 2.x requirement in the WebSocket handshake ([#1588](https://github.com/AlphaJack/honig/pull/1588))
- Write channels.rs only with the codec functions a generated side calls ([#1582](https://github.com/AlphaJack/honig/pull/1582))
- Point a diagnostic inside what an overlay added into the overlay ([#1572](https://github.com/AlphaJack/honig/pull/1572))
- Point a diagnostic inside a schema that the 3.1 or 3.2 upgrade reshaped where it is written ([#1575](https://github.com/AlphaJack/honig/pull/1575))
- Point the warnings and items of a Swagger 2.0 description where it is written ([#1571](https://github.com/AlphaJack/honig/pull/1571))
- Point the generated items of an upgraded AsyncAPI 1.x or 2.x document where it is written ([#1569](https://github.com/AlphaJack/honig/pull/1569))
- Point the diagnostics of an upgraded AsyncAPI 1.x or 2.x document where it is written ([#1566](https://github.com/AlphaJack/honig/pull/1566))
- Encode the characters of an AsyncAPI address that a URL path refuses ([#1563](https://github.com/AlphaJack/honig/pull/1563))
- Point the types of an AsyncAPI description at their lines there ([#1564](https://github.com/AlphaJack/honig/pull/1564))
- Report the error of the union branch whose constant the value carries ([#1562](https://github.com/AlphaJack/honig/pull/1562))
- Warn when the replies of an AsyncAPI document show neither side because they point both ways ([#1557](https://github.com/AlphaJack/honig/pull/1557))
- Read the HTTP channels of an AsyncAPI document that describes the client from the server's side ([#1550](https://github.com/AlphaJack/honig/pull/1550))
- Import the types in a generated client only when a socket message refers to one ([#1549](https://github.com/AlphaJack/honig/pull/1549))
- Serve the channels of an AsyncAPI description under the pathname of their server ([#1551](https://github.com/AlphaJack/honig/pull/1551))
- Open a WebSocket whose AsyncAPI address has no leading slash at its path ([#1540](https://github.com/AlphaJack/honig/pull/1540))
- Open a WebSocket of the generated client within its max_pattern_time ([#1536](https://github.com/AlphaJack/honig/pull/1536))
- Compare header names in any case ([#1505](https://github.com/AlphaJack/honig/pull/1505))
- Refuse an additionalOperations key that is no HTTP method ([#1475](https://github.com/AlphaJack/honig/pull/1475))
- Generate the callbacks of an operation under additionalOperations ([#1471](https://github.com/AlphaJack/honig/pull/1471))

### Optimized

#### Runtime

- Wake the timer thread only for a deadline before the time it planned to wake ([#1567](https://github.com/AlphaJack/honig/pull/1567))

#### Generator

- **Breaking:** Generate builders only for the values a crate builds ([#1477](https://github.com/AlphaJack/honig/pull/1477))
- List the keywords of each category in a table built at compile time ([#1541](https://github.com/AlphaJack/honig/pull/1541))
- Build release binaries with fat LTO and one codegen unit ([#1526](https://github.com/AlphaJack/honig/pull/1526))
- Decode every union from its buffered text ([#1476](https://github.com/AlphaJack/honig/pull/1476))
- Parse each generated item once ([#1466](https://github.com/AlphaJack/honig/pull/1466))

## [0.0.7](https://github.com/AlphaJack/honig/compare/v0.0.6...v0.0.7) - 2026-12-16

### Added

#### Generator

- **Breaking:** Name the alias of a handler's request ops::x::Request ([#1411](https://github.com/AlphaJack/honig/pull/1411))
- Convert a branch into its checked union when no other branch can match it ([#1459](https://github.com/AlphaJack/honig/pull/1459))

### Fixed

#### Runtime

- Send no Content-Length for the empty body of a declared HEAD operation ([#1448](https://github.com/AlphaJack/honig/pull/1448))

#### Generator

- **Breaking:** Drop the credentials of a client without path operations ([#1436](https://github.com/AlphaJack/honig/pull/1436))
- **Breaking:** Name every leading sign of a string enum value as a word ([#1430](https://github.com/AlphaJack/honig/pull/1430))
- Drop the content-type check of the fallback media type of a response ([#1453](https://github.com/AlphaJack/honig/pull/1453))
- Load an external Example Object of an examples map ([#1457](https://github.com/AlphaJack/honig/pull/1457))
- Keep the JSON of a link's response body apart from its arguments ([#1446](https://github.com/AlphaJack/honig/pull/1446))
- Check the example of a JSON response header ([#1452](https://github.com/AlphaJack/honig/pull/1452))
- Keep deprecated on an inline item type ([#1450](https://github.com/AlphaJack/honig/pull/1450))
- Check the keywords beside the $ref of additionalProperties ([#1449](https://github.com/AlphaJack/honig/pull/1449))
- Keep the strings after a raw identifier raw ([#1443](https://github.com/AlphaJack/honig/pull/1443))
- Leave out a default beside a $ref that its target refuses ([#1444](https://github.com/AlphaJack/honig/pull/1444))
- Compare a bound at an end of an integer type with == ([#1438](https://github.com/AlphaJack/honig/pull/1438))
- Type a reference to a nullable alias the same in every order ([#1439](https://github.com/AlphaJack/honig/pull/1439))
- Start the line after a short inner attribute of a file on its own ([#1403](https://github.com/AlphaJack/honig/pull/1403))

#### CLI

- Keep the places of a description with an integer past 64 bits ([#1437](https://github.com/AlphaJack/honig/pull/1437))

### Optimized

#### Generator

- **Breaking:** Generate no request type that no request carries ([#1415](https://github.com/AlphaJack/honig/pull/1415))

## [0.0.6](https://github.com/AlphaJack/honig/compare/v0.0.5...v0.0.6) - 2026-12-13

### Added

#### Runtime

- Add a body limit per operation with max_body_bytes_for ([#1383](https://github.com/AlphaJack/honig/pull/1383))

### Fixed

#### Runtime

- Refuse a request body that is not its media type as Decode, not Invalid ([#1401](https://github.com/AlphaJack/honig/pull/1401))
- Read a JSON, form or multipart body whole when a binary one is declared next to it ([#1379](https://github.com/AlphaJack/honig/pull/1379))
- Keep the builder states Checked and Set without Copy ([#1400](https://github.com/AlphaJack/honig/pull/1400))
- Read on at most 1024 refused bodies at once ([#1382](https://github.com/AlphaJack/honig/pull/1382))
- Refuse an HTTP date whose day name contradicts its date ([#1381](https://github.com/AlphaJack/honig/pull/1381))

#### Generator

- **Breaking:** Fill in a required null field and take () for an optional one ([#1395](https://github.com/AlphaJack/honig/pull/1395))
- Report a path with a character that a URL path cannot contain ([#1397](https://github.com/AlphaJack/honig/pull/1397))
- Drop the warning about a schema without type ([#1396](https://github.com/AlphaJack/honig/pull/1396))
- Warn once per object about unwrapped XML arrays that share an item name ([#1393](https://github.com/AlphaJack/honig/pull/1393))
- End every warning with what to do ([#1391](https://github.com/AlphaJack/honig/pull/1391))
- Stop warning about each array in a deepObject value ([#1388](https://github.com/AlphaJack/honig/pull/1388))

#### CLI

- Refuse to generate when a dependency that generated code uses is missing ([#1394](https://github.com/AlphaJack/honig/pull/1394))

### Optimized

#### Runtime

- Keep no copy of the request in the boxed future of ApiService::call ([#1389](https://github.com/AlphaJack/honig/pull/1389))

#### Generator

- Box the future of an operation once for each request ([#1386](https://github.com/AlphaJack/honig/pull/1386))

## [0.0.5](https://github.com/AlphaJack/honig/compare/v0.0.4...v0.0.5) - 2026-12-12

### Added

#### Runtime

- **Breaking:** Keep the headers of an undeclared status ([#1335](https://github.com/AlphaJack/honig/pull/1335))
- Retry a request whose operation declares Idempotency-Key in IdempotentOnly ([#1345](https://github.com/AlphaJack/honig/pull/1345))

#### Generator

- **Breaking:** Return the one error body type from error_response ([#1344](https://github.com/AlphaJack/honig/pull/1344))
- **Breaking:** Select operations by id and by first tag in one table ([#1334](https://github.com/AlphaJack/honig/pull/1334))
- Order mod.rs by layer: the re-exports of Honig, types, operations, server, client ([#1374](https://github.com/AlphaJack/honig/pull/1374))
- Send a required parameter with one allowed value without an argument ([#1331](https://github.com/AlphaJack/honig/pull/1331))

#### CLI

- Show each diagnostic with its line of the source and color ([#1364](https://github.com/AlphaJack/honig/pull/1364))
- Print each problem at its file, line and column ([#1361](https://github.com/AlphaJack/honig/pull/1361))

#### Playground

- Build the code around the module from the generator's IR ([#1365](https://github.com/AlphaJack/honig/pull/1365))
- Open the Rust item of a schema on Ctrl or Cmd click, and show an item's schema ([#1362](https://github.com/AlphaJack/honig/pull/1362))

### Fixed

- Answer a target that is not a path with 400 and a method that no operation declares with 501 ([#1311](https://github.com/AlphaJack/honig/pull/1311))

#### Runtime

- **Breaking:** Refuse an HTTP/1.1 request without one valid Host and a target outside ASCII ([#1378](https://github.com/AlphaJack/honig/pull/1378))
- Climb out of the base URL for an operation server with .. ([#1360](https://github.com/AlphaJack/honig/pull/1360))
- Send a query string of another media type as is ([#1341](https://github.com/AlphaJack/honig/pull/1341))
- Send a text query string as the query ([#1338](https://github.com/AlphaJack/honig/pull/1338))
- Send a deepObject array as name[]=item and read it back ([#1333](https://github.com/AlphaJack/honig/pull/1333))
- Send a relative operation server under the base URL ([#1351](https://github.com/AlphaJack/honig/pull/1351))
- Accept a wrapped tuple variant in responses! ([#1340](https://github.com/AlphaJack/honig/pull/1340))
- Send the nested arrays of a deepObject value in brackets and read them back ([#1339](https://github.com/AlphaJack/honig/pull/1339))
- Refuse a body in a content coding that the server does not inflate ([#1337](https://github.com/AlphaJack/honig/pull/1337))
- Decode a string const that spells a bool or a number from text ([#1332](https://github.com/AlphaJack/honig/pull/1332))
- Keep the pointer of a field that a union branch refuses ([#1327](https://github.com/AlphaJack/honig/pull/1327))
- Accept a wrapped into_result signature in responses! ([#1326](https://github.com/AlphaJack/honig/pull/1326))
- Resend a POST event stream only to resume after an event id ([#1321](https://github.com/AlphaJack/honig/pull/1321))
- Refuse a \u escape without four hex digits in a member that a type skips ([#1317](https://github.com/AlphaJack/honig/pull/1317))

#### Generator

- **Breaking:** Refuse a schema whose types leave no value ([#1363](https://github.com/AlphaJack/honig/pull/1363))
- **Breaking:** Select an operation by its operationId only, as the description writes it ([#1346](https://github.com/AlphaJack/honig/pull/1346))
- **Breaking:** Read a body with an itemSchema, or a JSON lines name with an x- prefix, as JSON lines ([#1343](https://github.com/AlphaJack/honig/pull/1343))
- **Breaking:** Keep operations free of the client and the server ([#1313](https://github.com/AlphaJack/honig/pull/1313))
- Try an integer on the number branch of a union ([#1348](https://github.com/AlphaJack/honig/pull/1348))
- Tell oneOf branches apart through refs, allOf enums, not and property types ([#1359](https://github.com/AlphaJack/honig/pull/1359))
- Mark the builder setter of a deprecated property or parameter deprecated ([#1358](https://github.com/AlphaJack/honig/pull/1358))
- Point a union error at the place inside the value where its branch fails ([#1354](https://github.com/AlphaJack/honig/pull/1354))
- Read an enum of null alone as the null type ([#1349](https://github.com/AlphaJack/honig/pull/1349))
- Decode a oneOf whose discriminator maps no inline branch ([#1347](https://github.com/AlphaJack/honig/pull/1347))
- Warn about each array inside a deepObject value ([#1342](https://github.com/AlphaJack/honig/pull/1342))
- Derive both serde traits for the type of a JSON part ([#1336](https://github.com/AlphaJack/honig/pull/1336))
- Load a YAML description with many aliases of one anchor ([#1330](https://github.com/AlphaJack/honig/pull/1330))
- Stream a sequence response under a range status ([#1329](https://github.com/AlphaJack/honig/pull/1329))
- Emit built_arg only beside a generated client ([#1328](https://github.com/AlphaJack/honig/pull/1328))
- Decode a oneOf without its discriminator when two branches share a tag value ([#1325](https://github.com/AlphaJack/honig/pull/1325))
- Point an example of a 3.0 schema at its example keyword ([#1324](https://github.com/AlphaJack/honig/pull/1324))
- Load a YAML integer beyond 64 bits as the nearest f64 ([#1322](https://github.com/AlphaJack/honig/pull/1322))
- Warn on an x-rust-type that Honig cannot use ([#1308](https://github.com/AlphaJack/honig/pull/1308))
- Keep an optional streamed body that comes without Content-Type ([#1302](https://github.com/AlphaJack/honig/pull/1302))

#### CLI

- Show the pointer instead of a source line too long to read ([#1371](https://github.com/AlphaJack/honig/pull/1371))

#### Playground

- List each type and operation from the generator's own index ([#1357](https://github.com/AlphaJack/honig/pull/1357))

### Optimized

#### Runtime

- Decode a string enum without allocating a String for its value ([#1305](https://github.com/AlphaJack/honig/pull/1305))
- Read no thread local in the checks of a type without a pattern ([#1304](https://github.com/AlphaJack/honig/pull/1304))
- Parse each range of Accept once for each offered media type ([#1323](https://github.com/AlphaJack/honig/pull/1323))
- Store the future of a request once in its pattern time limit ([#1318](https://github.com/AlphaJack/honig/pull/1318))

#### Generator

- Route the path that the server already split from its target ([#1320](https://github.com/AlphaJack/honig/pull/1320))

## [0.0.4](https://github.com/AlphaJack/honig/compare/v0.0.3...v0.0.4) - 2026-12-10

### Added

- Limit the time of a pattern match on the client ([#1226](https://github.com/AlphaJack/honig/pull/1226))
- **Breaking:** Pick format types with runtime features and never edit Cargo.toml ([#285](https://github.com/AlphaJack/honig/pull/285))
- **Breaking:** Check each credential with a verify method of its scheme on the Api ([#229](https://github.com/AlphaJack/honig/pull/229))
- **Breaking:** Fill only RFC 9457 error bodies, and map any other in the Api's error_response ([#215](https://github.com/AlphaJack/honig/pull/215))

#### Runtime

- **Breaking:** Name the schema keyword that each violation breaks ([#1208](https://github.com/AlphaJack/honig/pull/1208))
- **Breaking:** Type a declared status on an event stream reconnect ([#1014](https://github.com/AlphaJack/honig/pull/1014))
- **Breaking:** Drop the cookie, multipart and oauth features ([#1000](https://github.com/AlphaJack/honig/pull/1000))
- **Breaking:** Seal ErrorBody ([#972](https://github.com/AlphaJack/honig/pull/972))
- **Breaking:** Mark runtime types non-exhaustive and seal the traits of generated code ([#970](https://github.com/AlphaJack/honig/pull/970))
- **Breaking:** Give each fact of a request one accessor ([#967](https://github.com/AlphaJack/honig/pull/967))
- **Breaking:** Give an operation layer the operation and the credentials ([#956](https://github.com/AlphaJack/honig/pull/956))
- **Breaking:** Identify a refused request by its trace id ([#744](https://github.com/AlphaJack/honig/pull/744))
- **Breaking:** Let the transport send a cookie credential with a setter of its own ([#734](https://github.com/AlphaJack/honig/pull/734))
- **Breaking:** Build an error from its body alone ([#670](https://github.com/AlphaJack/honig/pull/670))
- **Breaking:** Instrument requests only with a tracing span ([#667](https://github.com/AlphaJack/honig/pull/667))
- **Breaking:** Answer an error with a body of the declared media type or as text ([#551](https://github.com/AlphaJack/honig/pull/551))
- **Breaking:** Rename into_axum to into_router ([#511](https://github.com/AlphaJack/honig/pull/511))
- **Breaking:** Add a Decimal128 type for a decimal128 number ([#498](https://github.com/AlphaJack/honig/pull/498))
- **Breaking:** Hand the wide event to layers in the response ([#408](https://github.com/AlphaJack/honig/pull/408))
- **Breaking:** Require authenticate on a server whose description declares security ([#224](https://github.com/AlphaJack/honig/pull/224))
- **Breaking:** Hold a time with its offset in plain numbers ([#113](https://github.com/AlphaJack/honig/pull/113))
- **Breaking:** Validate the text of a library type in responses too ([#59](https://github.com/AlphaJack/honig/pull/59))
- **Breaking:** Convert any error of a handler into a 500 ([#957](https://github.com/AlphaJack/honig/pull/957))
- **Breaking:** Drop into_router ([#824](https://github.com/AlphaJack/honig/pull/824))
- **Breaking:** Compare a Decimal by its number ([#686](https://github.com/AlphaJack/honig/pull/686))
- **Breaking:** Set the error format only in the Api ([#603](https://github.com/AlphaJack/honig/pull/603))
- **Breaking:** Remove the name of MatchedOperation ([#526](https://github.com/AlphaJack/honig/pull/526))
- **Breaking:** Give the method of an event and of an exchange as http::Method ([#522](https://github.com/AlphaJack/honig/pull/522))
- Retry only idempotent methods in the middleware transport ([#516](https://github.com/AlphaJack/honig/pull/516))
- Build an ApiError without the path of its status ([#513](https://github.com/AlphaJack/honig/pull/513))
- Send an own JSON error body with Rejection::json ([#232](https://github.com/AlphaJack/honig/pull/232))
- Hold a sequence to minItems, maxItems and uniqueItems as it arrives ([#68](https://github.com/AlphaJack/honig/pull/68))
- Read the trace ID of the request in its checks, layers, handler and error_response with honig::trace_id ([#1272](https://github.com/AlphaJack/honig/pull/1272))
- Name the trace ID of a refused request with RejectedRequest::trace_id ([#1269](https://github.com/AlphaJack/honig/pull/1269))
- Limit the time of a pattern match on the server, and refuse a value whose match stopped ([#1225](https://github.com/AlphaJack/honig/pull/1225))
- Name the trace of a request in the server-timing of its response ([#1221](https://github.com/AlphaJack/honig/pull/1221))
- Read a checked format text with as_str ([#1200](https://github.com/AlphaJack/honig/pull/1200))
- Shorten granted credentials, build errors and token sources ([#974](https://github.com/AlphaJack/honig/pull/974))
- Produce a stream of items from a closure ([#660](https://github.com/AlphaJack/honig/pull/660))
- Keep an event stream alive with a heartbeat by default ([#601](https://github.com/AlphaJack/honig/pull/601))
- Send events from an iterator and set the retry as a method ([#599](https://github.com/AlphaJack/honig/pull/599))
- Receive the next item of a stream without a trait ([#559](https://github.com/AlphaJack/honig/pull/559))
- Add ClientAddr for the address of the client behind a proxy ([#523](https://github.com/AlphaJack/honig/pull/523))
- Shorter forms for one validator, a collected blob and an event ([#514](https://github.com/AlphaJack/honig/pull/514))
- Add Blob::try_stream for a body that can fail partway ([#507](https://github.com/AlphaJack/honig/pull/507))
- Name the scopes that a 403 for insufficient_scope requires ([#506](https://github.com/AlphaJack/honig/pull/506))

#### Generator

- **Breaking:** Type the Error of an operation without failures as Infallible ([#1168](https://github.com/AlphaJack/honig/pull/1168))
- **Breaking:** Pass a decoded response header to a link ([#985](https://github.com/AlphaJack/honig/pull/985))
- **Breaking:** Pass a handler its request as one value ([#971](https://github.com/AlphaJack/honig/pull/971))
- **Breaking:** Pass the OAuth client settings once and poll the device flow ([#966](https://github.com/AlphaJack/honig/pull/966))
- **Breaking:** Return the error answers of a call as a typed enum ([#958](https://github.com/AlphaJack/honig/pull/958))
- **Breaking:** Take the base URL in the client and expose encode_request and decode_response ([#933](https://github.com/AlphaJack/honig/pull/933))
- **Breaking:** Give the context of a handler no lifetime ([#934](https://github.com/AlphaJack/honig/pull/934))
- **Breaking:** Give a token source the operation as an enum ([#927](https://github.com/AlphaJack/honig/pull/927))
- **Breaking:** Name every check type after the pointer of its schema ([#903](https://github.com/AlphaJack/honig/pull/903))
- **Breaking:** Declare the enum of the operations in operations for client and server ([#899](https://github.com/AlphaJack/honig/pull/899))
- **Breaking:** Drop the Result alias of each operation and the second path to its scopes ([#897](https://github.com/AlphaJack/honig/pull/897))
- **Breaking:** Name the check types inside an allOf member after it ([#902](https://github.com/AlphaJack/honig/pull/902))
- **Breaking:** Build the parameters of a linked operation ([#900](https://github.com/AlphaJack/honig/pull/900))
- **Breaking:** Move the server list of the description to operations ([#898](https://github.com/AlphaJack/honig/pull/898))
- **Breaking:** Decode every branch of an anyOf whose objects overlap ([#809](https://github.com/AlphaJack/honig/pull/809))
- **Breaking:** Drop the params argument of a handler that has nothing to decode ([#735](https://github.com/AlphaJack/honig/pull/735))
- **Breaking:** Name an untitled union branch after its kind ([#726](https://github.com/AlphaJack/honig/pull/726))
- **Breaking:** Accept anything that converts without loss in new ([#722](https://github.com/AlphaJack/honig/pull/722))
- **Breaking:** Move OAuth2 flows into a module per scheme ([#671](https://github.com/AlphaJack/honig/pull/671))
- **Breaking:** Name a client without its transport ([#669](https://github.com/AlphaJack/honig/pull/669))
- **Breaking:** Return one error type from a call and its into_result ([#668](https://github.com/AlphaJack/honig/pull/668))
- **Breaking:** Type an XML body that is a list or a value ([#661](https://github.com/AlphaJack/honig/pull/661))
- **Breaking:** Call an operation without parameters without an argument ([#654](https://github.com/AlphaJack/honig/pull/654))
- **Breaking:** Accept anything that converts into text in new ([#656](https://github.com/AlphaJack/honig/pull/656))
- **Breaking:** Return the struct from build when no field can fail ([#655](https://github.com/AlphaJack/honig/pull/655))
- **Breaking:** Name the plain struct of a checked struct after its properties ([#652](https://github.com/AlphaJack/honig/pull/652))
- **Breaking:** Put the webhook side in a module with the names of the main side ([#611](https://github.com/AlphaJack/honig/pull/611))
- **Breaking:** Pass the verified value of a single security alternative directly ([#604](https://github.com/AlphaJack/honig/pull/604))
- **Breaking:** Name a callback operation by its callback ([#602](https://github.com/AlphaJack/honig/pull/602))
- **Breaking:** Name a signed enum value for its sign ([#600](https://github.com/AlphaJack/honig/pull/600))
- **Breaking:** Return a shared Copy property by value ([#598](https://github.com/AlphaJack/honig/pull/598))
- **Breaking:** Name a format type only through api ([#555](https://github.com/AlphaJack/honig/pull/555))
- **Breaking:** Encode a shared response body in the negotiated media type ([#552](https://github.com/AlphaJack/honig/pull/552))
- **Breaking:** Return a 304 to a conditional request as a response ([#550](https://github.com/AlphaJack/honig/pull/550))
- **Breaking:** Pick a webhook server by enum ([#547](https://github.com/AlphaJack/honig/pull/547))
- **Breaking:** Join a leading capital with the next word in a snake name ([#546](https://github.com/AlphaJack/honig/pull/546))
- **Breaking:** Drop Deref from checked types ([#544](https://github.com/AlphaJack/honig/pull/544))
- **Breaking:** Pass the security alternative to a handler as an argument ([#543](https://github.com/AlphaJack/honig/pull/543))
- **Breaking:** Send a cookie session from the browser or a cookie jar ([#531](https://github.com/AlphaJack/honig/pull/531))
- **Breaking:** Give an operation whose response is a sequence one method that streams ([#520](https://github.com/AlphaJack/honig/pull/520))
- **Breaking:** Return the typed response from the stream method of a binary body ([#508](https://github.com/AlphaJack/honig/pull/508))
- **Breaking:** Rename the Otherwise variant of a conditional schema to Else ([#497](https://github.com/AlphaJack/honig/pull/497))
- **Breaking:** Rename keep_unknown_fields to keep_unknown_properties ([#494](https://github.com/AlphaJack/honig/pull/494))
- **Breaking:** Place the root of a module by mod_rs alone ([#486](https://github.com/AlphaJack/honig/pull/486))
- **Breaking:** Give into_result a Success struct for any body with headers ([#457](https://github.com/AlphaJack/honig/pull/457))
- **Breaking:** Number pattern maps in the order of their pattern text ([#407](https://github.com/AlphaJack/honig/pull/407))
- **Breaking:** Give into_result a Success struct when two values share a type ([#404](https://github.com/AlphaJack/honig/pull/404))
- **Breaking:** Give each operation its security as a typed value ([#379](https://github.com/AlphaJack/honig/pull/379))
- **Breaking:** Type the OAuth scopes of the client ([#345](https://github.com/AlphaJack/honig/pull/345))
- **Breaking:** Give a range or default response a status type of its own codes ([#343](https://github.com/AlphaJack/honig/pull/343))
- **Breaking:** Build a bounded integer in a constant with new ([#338](https://github.com/AlphaJack/honig/pull/338))
- **Breaking:** Remove the chrono date types ([#280](https://github.com/AlphaJack/honig/pull/280))
- **Breaking:** Let the caller name one of several operation servers ([#246](https://github.com/AlphaJack/honig/pull/246))
- **Breaking:** Build every struct and Params by name, and keep new only where it cannot swap ([#240](https://github.com/AlphaJack/honig/pull/240))
- **Breaking:** Serve a list of operations and keep only the types that the listed operations reach ([#236](https://github.com/AlphaJack/honig/pull/236))
- **Breaking:** List the servers once as client::SERVERS ([#233](https://github.com/AlphaJack/honig/pull/233))
- **Breaking:** Fill a required const field in new and builder instead of taking it ([#231](https://github.com/AlphaJack/honig/pull/231))
- **Breaking:** Write a default into the code as the description has it ([#212](https://github.com/AlphaJack/honig/pull/212))
- **Breaking:** Make a list or map component with keywords a checked type ([#209](https://github.com/AlphaJack/honig/pull/209))
- **Breaking:** Type the values of patternProperties on an object without properties ([#208](https://github.com/AlphaJack/honig/pull/208))
- **Breaking:** Type the values of patternProperties beside declared properties ([#202](https://github.com/AlphaJack/honig/pull/202))
- **Breaking:** Type an enum of objects or mixed values as a union of constants ([#201](https://github.com/AlphaJack/honig/pull/201))
- **Breaking:** Type a const of an object or list as a unit struct ([#200](https://github.com/AlphaJack/honig/pull/200))
- **Breaking:** Keep the absence of a property that a dependent keyword reads ([#191](https://github.com/AlphaJack/honig/pull/191))
- **Breaking:** Build only the structs that a builder shortens ([#99](https://github.com/AlphaJack/honig/pull/99))
- **Breaking:** Require the formats table instead of reading the dependencies ([#98](https://github.com/AlphaJack/honig/pull/98))
- **Breaking:** Return BuildError from try_from and parse ([#93](https://github.com/AlphaJack/honig/pull/93))
- **Breaking:** Check every keyword while decoding and drop runtime::Validate ([#61](https://github.com/AlphaJack/honig/pull/61))
- **Breaking:** Give a format without its library a checked text type ([#124](https://github.com/AlphaJack/honig/pull/124))
- **Breaking:** Give every constrained string and number a checked type ([#57](https://github.com/AlphaJack/honig/pull/57))
- **Breaking:** Close enums and unions ([#56](https://github.com/AlphaJack/honig/pull/56))
- Convert an integer that its bounds keep from 0 to u16::MAX into a usize ([#1268](https://github.com/AlphaJack/honig/pull/1268))
- Let a client call with one required value accept the value ([#1222](https://github.com/AlphaJack/honig/pull/1222))
- Implement Debug and Eq wherever a generated type can ([#1163](https://github.com/AlphaJack/honig/pull/1163))
- Set the optional parameters of a call by method ([#968](https://github.com/AlphaJack/honig/pull/968))
- Print the example checks as a table of raw strings ([#666](https://github.com/AlphaJack/honig/pull/666))
- Show the body in the error of into_result ([#659](https://github.com/AlphaJack/honig/pull/659))
- Put the API in the one header line of each file ([#580](https://github.com/AlphaJack/honig/pull/580))
- Check a required-only anyOf branch by its names ([#576](https://github.com/AlphaJack/honig/pull/576))
- Print the entries of each Honig macro one per line ([#573](https://github.com/AlphaJack/honig/pull/573))
- Build a response type from its request type ([#564](https://github.com/AlphaJack/honig/pull/564))
- Wrap a union branch with into and read a shared property ([#561](https://github.com/AlphaJack/honig/pull/561))
- Construct a response from each of its values ([#473](https://github.com/AlphaJack/honig/pull/473))
- Turn a string enum into its text with into and as_ref ([#470](https://github.com/AlphaJack/honig/pull/470))
- Build a length-checked string in a constant ([#467](https://github.com/AlphaJack/honig/pull/467))
- Name the setter to call when an operation lacks credentials ([#406](https://github.com/AlphaJack/honig/pull/406))
- Name integer enum values with an object of x-enum-varnames ([#400](https://github.com/AlphaJack/honig/pull/400))
- Give a bounded checked integer a const constructor that fails a build on a literal outside its limits ([#329](https://github.com/AlphaJack/honig/pull/329))
- Give each operation a Result alias that its handler returns ([#281](https://github.com/AlphaJack/honig/pull/281))
- Check every documented example, decoded from its JSON text ([#213](https://github.com/AlphaJack/honig/pull/213))
- Check dependentRequired of a name that the struct does not declare ([#192](https://github.com/AlphaJack/honig/pull/192))
- Bind a generic to the outermost resource that declares its dynamicAnchor ([#189](https://github.com/AlphaJack/honig/pull/189))
- Split draft 7 dependencies into dependentRequired and dependentSchemas ([#187](https://github.com/AlphaJack/honig/pull/187))
- Check keywords beside a $ref in generated code ([#186](https://github.com/AlphaJack/honig/pull/186))
- Check keywords of one kind beside an implied shape in generated code ([#185](https://github.com/AlphaJack/honig/pull/185))
- Count the branches of a oneOf or anyOf that no union tells apart in generated code ([#184](https://github.com/AlphaJack/honig/pull/184))
- Refuse any value of a false schema and type implied shapes in generated code ([#182](https://github.com/AlphaJack/honig/pull/182))
- Check keywords of one kind on a schema without type in generated code ([#180](https://github.com/AlphaJack/honig/pull/180))
- Check dependentSchemas of an undeclared name in generated code ([#176](https://github.com/AlphaJack/honig/pull/176))
- Check propertyNames of any schema in generated code ([#175](https://github.com/AlphaJack/honig/pull/175))
- Bind a generic to a site that declares its dynamicAnchor at its root ([#177](https://github.com/AlphaJack/honig/pull/177))
- Type a dynamicRef to an anchor that one resource declares ([#174](https://github.com/AlphaJack/honig/pull/174))
- Check unevaluatedItems in generated code ([#171](https://github.com/AlphaJack/honig/pull/171))
- Check unevaluatedProperties in generated code ([#170](https://github.com/AlphaJack/honig/pull/170))
- Compare enum and const values that no type holds in generated code ([#167](https://github.com/AlphaJack/honig/pull/167))
- Check each member of an allOf that one type cannot hold in generated code ([#172](https://github.com/AlphaJack/honig/pull/172))
- Check keywords beside a union in generated code ([#166](https://github.com/AlphaJack/honig/pull/166))
- Check tuples item by item in generated code ([#165](https://github.com/AlphaJack/honig/pull/165))
- Check additionalProperties beside patternProperties in generated code ([#173](https://github.com/AlphaJack/honig/pull/173))
- Check patternProperties of several patterns in generated code ([#164](https://github.com/AlphaJack/honig/pull/164))
- Check required, uniqueItems and format without a type in generated code ([#163](https://github.com/AlphaJack/honig/pull/163))
- Count the branches of a tagged oneOf in generated code ([#160](https://github.com/AlphaJack/honig/pull/160))
- Type an anyOf with a branch of any value ([#169](https://github.com/AlphaJack/honig/pull/169))
- Check contains in generated code ([#159](https://github.com/AlphaJack/honig/pull/159))
- Check if, then and else in generated code ([#162](https://github.com/AlphaJack/honig/pull/162))
- Check dependentSchemas in generated code ([#157](https://github.com/AlphaJack/honig/pull/157))
- Check not in generated code ([#156](https://github.com/AlphaJack/honig/pull/156))
- Check keywords without a type in generated code ([#158](https://github.com/AlphaJack/honig/pull/158))
- Check patternProperties in generated code ([#154](https://github.com/AlphaJack/honig/pull/154))
- Check propertyNames in generated code ([#150](https://github.com/AlphaJack/honig/pull/150))
- Check dependentRequired in generated code ([#139](https://github.com/AlphaJack/honig/pull/139))
- Name the type of a string format in the formats table ([#127](https://github.com/AlphaJack/honig/pull/127))
- Read a response whose server added an enum value, a property or a union member ([#101](https://github.com/AlphaJack/honig/pull/101))
- Build a struct from raw values with one error ([#58](https://github.com/AlphaJack/honig/pull/58))
- Turn a response into its success with into_ok ([#100](https://github.com/AlphaJack/honig/pull/100))

#### CLI

- **Breaking:** Check a module with generate --check ([#488](https://github.com/AlphaJack/honig/pull/488))
- **Breaking:** Drop upgrade and bundle, and name the manifest flag --manifest ([#485](https://github.com/AlphaJack/honig/pull/485))
- **Breaking:** List the operations of a module once, for both halves ([#262](https://github.com/AlphaJack/honig/pull/262))
- Print the missing dependencies of generate as commands ([#657](https://github.com/AlphaJack/honig/pull/657))
- Print the handler of a new operation ([#515](https://github.com/AlphaJack/honig/pull/515))
- Add a module with init --module ([#512](https://github.com/AlphaJack/honig/pull/512))
- Generate before the honig dependency is added ([#491](https://github.com/AlphaJack/honig/pull/491))
- Fail on a warning with --deny-warnings ([#490](https://github.com/AlphaJack/honig/pull/490))

#### Playground

- Generate the module in the browser ([#585](https://github.com/AlphaJack/honig/pull/585))

### Fixed

- Import types into the builders from the types they use, not from their printed text ([#800](https://github.com/AlphaJack/honig/pull/800))
- Expand each server variable once ([#676](https://github.com/AlphaJack/honig/pull/676))

#### Runtime

- **Breaking:** Stop a client at max_body_bytes of a response or a stream item ([#1247](https://github.com/AlphaJack/honig/pull/1247))
- **Breaking:** Match a pattern without Unicode mode by UTF-16 units, as ECMA-262 does ([#1204](https://github.com/AlphaJack/honig/pull/1204))
- **Breaking:** Send one default error body and let error_response map it to the description ([#1215](https://github.com/AlphaJack/honig/pull/1215))
- **Breaking:** Refuse a problem body in an API that declares its own error schema ([#969](https://github.com/AlphaJack/honig/pull/969))
- **Breaking:** Answer 400 for a query string that does not decode ([#351](https://github.com/AlphaJack/honig/pull/351))
- **Breaking:** Answer 400 for a parameter that does not decode in its style ([#350](https://github.com/AlphaJack/honig/pull/350))
- **Breaking:** Refuse a body that is not UTF-8 and a JSON header that does not parse ([#349](https://github.com/AlphaJack/honig/pull/349))
- **Breaking:** Route a request once, so that a layer cannot send it to another operation ([#288](https://github.com/AlphaJack/honig/pull/288))
- **Breaking:** Leave a null object member out of every parameter ([#687](https://github.com/AlphaJack/honig/pull/687))
- Hide every credential from Debug ([#1084](https://github.com/AlphaJack/honig/pull/1084))
- Keep the refused value out of error messages ([#525](https://github.com/AlphaJack/honig/pull/525))
- Refuse an idn-hostname label that holds punctuation or symbols ([#130](https://github.com/AlphaJack/honig/pull/130))
- Hold a streamed request body to minItems, maxItems and uniqueItems ([#88](https://github.com/AlphaJack/honig/pull/88))
- Say why in the detail of a 404, 405 and 401 ([#1220](https://github.com/AlphaJack/honig/pull/1220))
- Keep an escaped comma inside an item of a query list ([#1085](https://github.com/AlphaJack/honig/pull/1085))
- Record a layer's refusal by its own status ([#1087](https://github.com/AlphaJack/honig/pull/1087))
- Record a 415 as unsupported_media_type, not bad_request ([#1024](https://github.com/AlphaJack/honig/pull/1024))
- Read on a body of a declared length past the limit before its 413 ([#1005](https://github.com/AlphaJack/honig/pull/1005))
- Renew a token before it expires and keep its refresh token ([#959](https://github.com/AlphaJack/honig/pull/959))
- Refuse a declared body past max_body_bytes before reading it ([#954](https://github.com/AlphaJack/honig/pull/954))
- Build a type with many required fields within the recursion limit ([#917](https://github.com/AlphaJack/honig/pull/917))
- Drop the position of a JSON error by its line and column, not by searching its text ([#878](https://github.com/AlphaJack/honig/pull/878))
- Name the wrong field of a server-sent event item ([#682](https://github.com/AlphaJack/honig/pull/682))
- Match a JSON part type in any case ([#691](https://github.com/AlphaJack/honig/pull/691))
- Refuse a deepObject key that is both a value and an object ([#678](https://github.com/AlphaJack/honig/pull/678))
- Drop the cookie entry that the browser check already refuses ([#696](https://github.com/AlphaJack/honig/pull/696))
- Keep 16 bytes per item to check uniqueItems on a stream ([#685](https://github.com/AlphaJack/honig/pull/685))
- Fail a sized body whose chunks add up to another length ([#681](https://github.com/AlphaJack/honig/pull/681))
- Keep the values of a string enum in a static ([#629](https://github.com/AlphaJack/honig/pull/629))
- Challenge a missing scope only for a bearer token ([#557](https://github.com/AlphaJack/honig/pull/557))
- Decode a oneOf from a JSON value as from its text ([#549](https://github.com/AlphaJack/honig/pull/549))
- Let a 413 over HTTP/1.1 reach a client that is still sending ([#524](https://github.com/AlphaJack/honig/pull/524))
- Answer 500 when a handler panics ([#459](https://github.com/AlphaJack/honig/pull/459))
- Document honig with its default features ([#421](https://github.com/AlphaJack/honig/pull/421))
- Export the browser transport, MaybeSend and MaybeSync ([#417](https://github.com/AlphaJack/honig/pull/417))
- Hide OAuth secrets from Debug ([#412](https://github.com/AlphaJack/honig/pull/412))

#### Generator

- **Breaking:** Import http, client and server once in an operation module and write no empty Params ([#1250](https://github.com/AlphaJack/honig/pull/1250))
- **Breaking:** Keep the shortest name of twins, whatever the order of the description ([#1076](https://github.com/AlphaJack/honig/pull/1076))
- **Breaking:** Number the checked members of a union by their schemas, not their positions ([#1073](https://github.com/AlphaJack/honig/pull/1073))
- **Breaking:** Name a security requirement of several schemes by their sorted names ([#1070](https://github.com/AlphaJack/honig/pull/1070))
- **Breaking:** Fetch remote references with graviola, without a C compiler ([#926](https://github.com/AlphaJack/honig/pull/926))
- **Breaking:** Write a plain schema named like a standard type as that type and escape the others ([#649](https://github.com/AlphaJack/honig/pull/649))
- **Breaking:** Name a check type after its owner and keyword, and drop the copy that repeats every variant ([#647](https://github.com/AlphaJack/honig/pull/647))
- **Breaking:** Give a property of one reference the referenced type ([#642](https://github.com/AlphaJack/honig/pull/642))
- **Breaking:** Box the largest variant of a union that is far larger than the next ([#640](https://github.com/AlphaJack/honig/pull/640))
- **Breaking:** Refuse a pattern that reads another way without Unicode mode ([#638](https://github.com/AlphaJack/honig/pull/638))
- **Breaking:** Keep the letters of every script in names ([#637](https://github.com/AlphaJack/honig/pull/637))
- **Breaking:** Keep a map of read-only objects clean and give each request copy its own name ([#636](https://github.com/AlphaJack/honig/pull/636))
- **Breaking:** Refuse `type: file` and array-form `items` instead of guessing ([#635](https://github.com/AlphaJack/honig/pull/635))
- **Breaking:** Decode a Set-Cookie that a browser hides ([#570](https://github.com/AlphaJack/honig/pull/570))
- **Breaking:** Give the response itself from into_result of a range ([#475](https://github.com/AlphaJack/honig/pull/475))
- **Breaking:** Put the client id first in every OAuth flow ([#472](https://github.com/AlphaJack/honig/pull/472))
- **Breaking:** Refuse two values of one type by position through aliases ([#471](https://github.com/AlphaJack/honig/pull/471))
- **Breaking:** Fail on a schema that accepts no value through false ([#466](https://github.com/AlphaJack/honig/pull/466))
- **Breaking:** Fail on an empty enum ([#463](https://github.com/AlphaJack/honig/pull/463))
- **Breaking:** Fail on a oneOf whose every branch has a twin ([#456](https://github.com/AlphaJack/honig/pull/456))
- **Breaking:** End the evaluation of a schema that applies itself ([#451](https://github.com/AlphaJack/honig/pull/451))
- **Breaking:** Check the format of a text body ([#389](https://github.com/AlphaJack/honig/pull/389))
- **Breaking:** Infer a union tag only from a required property ([#383](https://github.com/AlphaJack/honig/pull/383))
- **Breaking:** Keep else when several conditionals test one property ([#382](https://github.com/AlphaJack/honig/pull/382))
- **Breaking:** Apply then when the property an if tests is absent ([#381](https://github.com/AlphaJack/honig/pull/381))
- **Breaking:** Warn about a link pointer that reaches nothing and XML arrays of one item name ([#353](https://github.com/AlphaJack/honig/pull/353))
- **Breaking:** Fail generation for a limit that no check would run ([#352](https://github.com/AlphaJack/honig/pull/352))
- **Breaking:** Refuse an anchor that one resource declares twice ([#348](https://github.com/AlphaJack/honig/pull/348))
- **Breaking:** Fail generation for discriminated branches that only an unpinned tag separates ([#347](https://github.com/AlphaJack/honig/pull/347))
- **Breaking:** Fail generation for an anyOf whose objects cannot be told apart ([#346](https://github.com/AlphaJack/honig/pull/346))
- **Breaking:** Fail generation where a keyword would lose its meaning ([#342](https://github.com/AlphaJack/honig/pull/342))
- **Breaking:** Report every error of a description in one run ([#341](https://github.com/AlphaJack/honig/pull/341))
- **Breaking:** Fail generation on any error of the description ([#334](https://github.com/AlphaJack/honig/pull/334))
- **Breaking:** Fail generation for two templated paths that are the same ([#333](https://github.com/AlphaJack/honig/pull/333))
- **Breaking:** Fail generation for merged files that differ in dialect or identity and for an overlay of another description ([#326](https://github.com/AlphaJack/honig/pull/326))
- **Breaking:** Fail generation for a link that sets a parameter its target lacks ([#324](https://github.com/AlphaJack/honig/pull/324))
- **Breaking:** Fail generation for a default that its own schema refuses ([#320](https://github.com/AlphaJack/honig/pull/320))
- **Breaking:** Give into_result no tuple of two values of one type ([#318](https://github.com/AlphaJack/honig/pull/318))
- **Breaking:** Fail generation for an enum or const value outside its type ([#310](https://github.com/AlphaJack/honig/pull/310))
- **Breaking:** Fail generation for a derives key that names no type ([#317](https://github.com/AlphaJack/honig/pull/317))
- **Breaking:** Derive Default only for a struct with no required field ([#315](https://github.com/AlphaJack/honig/pull/315))
- **Breaking:** Fail generation for an unknown operation in the operations list ([#316](https://github.com/AlphaJack/honig/pull/316))
- **Breaking:** Fail generation when enum names do not pair with the values ([#308](https://github.com/AlphaJack/honig/pull/308))
- **Breaking:** Fail generation for a schema that no value of its type meets ([#309](https://github.com/AlphaJack/honig/pull/309))
- **Breaking:** Fail on two names that are one item in Rust and number media variants by media type ([#306](https://github.com/AlphaJack/honig/pull/306))
- **Breaking:** Refuse a server from a description with an unknown field ([#301](https://github.com/AlphaJack/honig/pull/301))
- **Breaking:** Fail generation when an overlay action selects no nodes ([#304](https://github.com/AlphaJack/honig/pull/304))
- **Breaking:** Name union variants by their sorted branch schemas, not by document order ([#245](https://github.com/AlphaJack/honig/pull/245))
- **Breaking:** Refuse a pattern that does not compile ([#63](https://github.com/AlphaJack/honig/pull/63))
- **Breaking:** Name the 2xx class Successful ([#474](https://github.com/AlphaJack/honig/pull/474))
- Write one impl block per type where two followed each other ([#1242](https://github.com/AlphaJack/honig/pull/1242))
- Send each request of a client through one call method ([#1245](https://github.com/AlphaJack/honig/pull/1245))
- Write plain index literals, derives in the usual order and a direct borrow ([#1241](https://github.com/AlphaJack/honig/pull/1241))
- Compile the client of a binary response with an optional If-None-Match ([#1233](https://github.com/AlphaJack/honig/pull/1233))
- Import the types of builders in a form that Rust 1.91 accepts ([#1206](https://github.com/AlphaJack/honig/pull/1206))
- Check the length and pattern of a format text before its format ([#1198](https://github.com/AlphaJack/honig/pull/1198))
- Keep the fields of a binary as private as their types ([#1183](https://github.com/AlphaJack/honig/pull/1183))
- Compile the credentials of a server whose schemes carry no value ([#1162](https://github.com/AlphaJack/honig/pull/1162))
- Write paths without a redundant self:: ([#1158](https://github.com/AlphaJack/honig/pull/1158))
- Import ApiError in server.rs, so a handler signature fits on one line ([#1097](https://github.com/AlphaJack/honig/pull/1097))
- Compare a default with its bounds as the runtime does ([#1086](https://github.com/AlphaJack/honig/pull/1086))
- Pass or_fun_call, option_if_let_else and string_lit_as_bytes ([#1081](https://github.com/AlphaJack/honig/pull/1081))
- Pass the strict lints in a binary whose operations are unimplemented ([#1080](https://github.com/AlphaJack/honig/pull/1080))
- Stop rustc from reporting what the handlers of a binary server call as dead ([#1068](https://github.com/AlphaJack/honig/pull/1068))
- Check patternProperties beside an allOf ([#1030](https://github.com/AlphaJack/honig/pull/1030))
- Check nothing for an if without then or else ([#1020](https://github.com/AlphaJack/honig/pull/1020))
- Follow a chain of references of any length ([#1003](https://github.com/AlphaJack/honig/pull/1003))
- Follow every chain of references with one walk ([#998](https://github.com/AlphaJack/honig/pull/998))
- Treat every descriptive keyword as asserting nothing ([#996](https://github.com/AlphaJack/honig/pull/996))
- Warn about a link key as the generated code reads it ([#945](https://github.com/AlphaJack/honig/pull/945))
- Read a JSON contentMediaType as any other JSON media type ([#943](https://github.com/AlphaJack/honig/pull/943))
- Compare JSON values with the equality of the runtime ([#941](https://github.com/AlphaJack/honig/pull/941))
- Check remote certificates with aws-lc-rs ([#919](https://github.com/AlphaJack/honig/pull/919))
- Build a link from an optional or nullable response field ([#916](https://github.com/AlphaJack/honig/pull/916))
- Resolve a reference into a path item before the upgrade moves it ([#908](https://github.com/AlphaJack/honig/pull/908))
- Warn on a link parameter that its target operation lacks ([#907](https://github.com/AlphaJack/honig/pull/907))
- Read a pattern of OAS 2.0 and 3.0 without Unicode mode ([#906](https://github.com/AlphaJack/honig/pull/906))
- Leave out enum values that the type forbids ([#905](https://github.com/AlphaJack/honig/pull/905))
- Import the types of an optional enum default in the client ([#904](https://github.com/AlphaJack/honig/pull/904))
- Decide from the checks whether a checked type reads its JSON ([#877](https://github.com/AlphaJack/honig/pull/877))
- Number operations that map to one Rust name in sorted order ([#872](https://github.com/AlphaJack/honig/pull/872))
- Name servers that share a description by their URL ([#873](https://github.com/AlphaJack/honig/pull/873))
- Number component names that clash in Rust instead of refusing them ([#871](https://github.com/AlphaJack/honig/pull/871))
- Give every schema of a ring of anyOf its meaning once ([#832](https://github.com/AlphaJack/honig/pull/832))
- Warn only about what a module filtered by operations keeps ([#816](https://github.com/AlphaJack/honig/pull/816))
- Read an externalValue the way the description is read ([#717](https://github.com/AlphaJack/honig/pull/717))
- Lead the overlap warning with what to change ([#713](https://github.com/AlphaJack/honig/pull/713))
- Decide a binary media type in one place ([#683](https://github.com/AlphaJack/honig/pull/683))
- Warn about a derive for an alias or a checked type ([#677](https://github.com/AlphaJack/honig/pull/677))
- Test the examples of email, hostname and decimal fields ([#674](https://github.com/AlphaJack/honig/pull/674))
- Route every server URL a description's variables expand to ([#684](https://github.com/AlphaJack/honig/pull/684))
- Check the version of fields inside callbacks ([#679](https://github.com/AlphaJack/honig/pull/679))
- Refuse a component link with an operationId and an operationRef ([#675](https://github.com/AlphaJack/honig/pull/675))
- Compare a default with enum and const by number ([#673](https://github.com/AlphaJack/honig/pull/673))
- Say why an XML body that is a union stays text, and stay silent for binary ([#663](https://github.com/AlphaJack/honig/pull/663))
- Keep the words of spec prose and allow doc_markdown in generated modules ([#646](https://github.com/AlphaJack/honig/pull/646))
- Write the serde attribute of each field so a wide struct compiles ([#645](https://github.com/AlphaJack/honig/pull/645))
- Say how to rename an operationId that two operations share ([#644](https://github.com/AlphaJack/honig/pull/644))
- Turn the HTML and glued words of spec prose into lint-clean rustdoc ([#643](https://github.com/AlphaJack/honig/pull/643))
- Leave out a default that its schema refuses instead of failing ([#641](https://github.com/AlphaJack/honig/pull/641))
- Check the items of a list once when their type checks them ([#639](https://github.com/AlphaJack/honig/pull/639))
- Allow only the lints that a generated module can trigger ([#634](https://github.com/AlphaJack/honig/pull/634))
- Allow the lints that the description decides in a generated module ([#632](https://github.com/AlphaJack/honig/pull/632))
- Compare a float query parameter with its default by its bits ([#631](https://github.com/AlphaJack/honig/pull/631))
- Keep a glued > and quotes around a code word from breaking doc lints ([#630](https://github.com/AlphaJack/honig/pull/630))
- List each evaluated name once in the check of unevaluated properties ([#628](https://github.com/AlphaJack/honig/pull/628))
- Take a request with no value to move as _ in from_request ([#627](https://github.com/AlphaJack/honig/pull/627))
- Name a tag module apart from the module that contains it ([#626](https://github.com/AlphaJack/honig/pull/626))
- Name the decode flags of a union of eleven or more branches apart ([#625](https://github.com/AlphaJack/honig/pull/625))
- Decode media types that decode the same way in one branch ([#624](https://github.com/AlphaJack/honig/pull/624))
- Return a constant callback URL as its text ([#623](https://github.com/AlphaJack/honig/pull/623))
- Check a closed object without an unused flag or value ([#622](https://github.com/AlphaJack/honig/pull/622))
- Match consecutive security alternatives of one variant as a range ([#621](https://github.com/AlphaJack/honig/pull/621))
- Return each error schema of error_schema as a const Option ([#620](https://github.com/AlphaJack/honig/pull/620))
- Call the one operation of a dispatch chunk without a match ([#619](https://github.com/AlphaJack/honig/pull/619))
- Apply a false or null parameter default without a closure ([#618](https://github.com/AlphaJack/honig/pull/618))
- Write an empty string default as String::new() ([#617](https://github.com/AlphaJack/honig/pull/617))
- Name the index of a list check apart from the index of its items' JSON ([#616](https://github.com/AlphaJack/honig/pull/616))
- Give a required property named like a builder method a setter with _ ([#615](https://github.com/AlphaJack/honig/pull/615))
- Keep the decode and encode helpers of an operation inside its handler ([#614](https://github.com/AlphaJack/honig/pull/614))
- Compare a value with equal bounds or a max length of 0 by == ([#613](https://github.com/AlphaJack/honig/pull/613))
- Encode a boxed response body of several media types through its box ([#612](https://github.com/AlphaJack/honig/pull/612))
- Leave a ref inside an extension alone and report a failed load at its ref ([#610](https://github.com/AlphaJack/honig/pull/610))
- Apply the default of a nullable union and of a one-value type ([#609](https://github.com/AlphaJack/honig/pull/609))
- Report a type that names no type once, with the names it accepts ([#608](https://github.com/AlphaJack/honig/pull/608))
- Check the length of a format kept as text on its str ([#607](https://github.com/AlphaJack/honig/pull/607))
- Skip no item in a check of items without a prefix ([#606](https://github.com/AlphaJack/honig/pull/606))
- Leave out the handler imports of a description without operations ([#605](https://github.com/AlphaJack/honig/pull/605))
- Tell anyOf branches apart by enums that share no value ([#596](https://github.com/AlphaJack/honig/pull/596))
- Skip rustfmt once in the root and re-export each module once ([#595](https://github.com/AlphaJack/honig/pull/595))
- Warn when a oneOf lists a value that an open branch accepts ([#588](https://github.com/AlphaJack/honig/pull/588))
- Leave only the description's prose in generated docs ([#583](https://github.com/AlphaJack/honig/pull/583))
- Leave out an allowReserved that does nothing in OpenAPI 3.0 ([#579](https://github.com/AlphaJack/honig/pull/579))
- Treat a tag whose enums never overlap as fixed ([#578](https://github.com/AlphaJack/honig/pull/578))
- Compare no length with zero in from_static ([#577](https://github.com/AlphaJack/honig/pull/577))
- Name the keyword and the fix in three unclear messages ([#575](https://github.com/AlphaJack/honig/pull/575))
- Merge a shared component that differs only in its text ([#574](https://github.com/AlphaJack/honig/pull/574))
- Report an undefined security scheme once ([#572](https://github.com/AlphaJack/honig/pull/572))
- Say that a oneOf refuses only a value that fits both branches ([#541](https://github.com/AlphaJack/honig/pull/541))
- Keep a name that an allOf member's pattern judges out of its additionalProperties type ([#530](https://github.com/AlphaJack/honig/pull/530))
- Drop StatusCode from the items that a module root reexports ([#521](https://github.com/AlphaJack/honig/pull/521))
- Say that keep_unknown_properties keeps an anyOf tie whole ([#505](https://github.com/AlphaJack/honig/pull/505))
- Keep the properties of every matching anyOf branch ([#499](https://github.com/AlphaJack/honig/pull/499))
- Apply an object or array default ([#495](https://github.com/AlphaJack/honig/pull/495))
- Warn when an XML body stays raw text ([#477](https://github.com/AlphaJack/honig/pull/477))
- Fail only on a schema that its value must meet ([#465](https://github.com/AlphaJack/honig/pull/465))
- Import the operations only where a client or server refers to them ([#461](https://github.com/AlphaJack/honig/pull/461))
- Name the $id that a reference resolves against ([#455](https://github.com/AlphaJack/honig/pull/455))
- Allow dead code in the server of a binary ([#454](https://github.com/AlphaJack/honig/pull/454))
- Make the security of an operation Clone ([#453](https://github.com/AlphaJack/honig/pull/453))
- Check an enum of null alone beside another keyword ([#432](https://github.com/AlphaJack/honig/pull/432))
- Print the bodies of builder and list macros one entry per line ([#420](https://github.com/AlphaJack/honig/pull/420))
- Hide the credentials of a client from Debug ([#413](https://github.com/AlphaJack/honig/pull/413))
- Warn about a required Authorization header parameter instead of failing ([#405](https://github.com/AlphaJack/honig/pull/405))
- Refuse integer bounds that its format or multipleOf leaves empty ([#403](https://github.com/AlphaJack/honig/pull/403))
- Encode a response from a borrow unless a body moves out ([#401](https://github.com/AlphaJack/honig/pull/401))
- Show a whole number of a wrong-type enum as the description wrote it ([#399](https://github.com/AlphaJack/honig/pull/399))
- Warn about an ignored Accept or Content-Type header parameter ([#398](https://github.com/AlphaJack/honig/pull/398))
- Report a scheme listed by name and by URI once ([#397](https://github.com/AlphaJack/honig/pull/397))
- Point at the second scope of two that are one variant ([#396](https://github.com/AlphaJack/honig/pull/396))
- Validate every subschema and let a closed branch overlap ([#394](https://github.com/AlphaJack/honig/pull/394))
- Point each diagnostic at its keyword ([#393](https://github.com/AlphaJack/honig/pull/393))
- Name an operation server by its URL when it has no name ([#392](https://github.com/AlphaJack/honig/pull/392))
- Treat a 2XX response as a success ([#391](https://github.com/AlphaJack/honig/pull/391))
- Compile a checked integer whose bound is outside its type ([#390](https://github.com/AlphaJack/honig/pull/390))
- Honor a 2.0 collectionFormat on header and path arrays ([#388](https://github.com/AlphaJack/honig/pull/388))
- Keep the collectionFormat of a 2.0 form array ([#387](https://github.com/AlphaJack/honig/pull/387))
- Warn instead of failing for a schema that no check enforces ([#358](https://github.com/AlphaJack/honig/pull/358))
- Check the limits beside x-rust-type instead of failing ([#357](https://github.com/AlphaJack/honig/pull/357))
- Check a length or pattern on base64 bytes instead of failing ([#356](https://github.com/AlphaJack/honig/pull/356))
- Check a pattern beside a typed format instead of failing ([#355](https://github.com/AlphaJack/honig/pull/355))
- Warn instead of failing for alike union branches and a 3.1 nullable ([#354](https://github.com/AlphaJack/honig/pull/354))
- Check the limits of a text body ([#335](https://github.com/AlphaJack/honig/pull/335))
- Refuse a server again when a scheme refers to no scheme ([#332](https://github.com/AlphaJack/honig/pull/332))
- Warn about a keyword that is left out next to a 3.0 ref ([#330](https://github.com/AlphaJack/honig/pull/330))
- Warn about a limit on a text or binary body that no check runs ([#328](https://github.com/AlphaJack/honig/pull/328))
- Warn about a default that no field of its type can have ([#327](https://github.com/AlphaJack/honig/pull/327))
- Refuse a server for a security scheme that it would read as another ([#323](https://github.com/AlphaJack/honig/pull/323))
- Answer 500 when a handler returns a status that its response variant does not stand for ([#319](https://github.com/AlphaJack/honig/pull/319))
- Keep every limit of a then beside those of the base schema ([#321](https://github.com/AlphaJack/honig/pull/321))
- Delete only generated files that a run no longer writes ([#312](https://github.com/AlphaJack/honig/pull/312))
- Refuse a server from a required Authorization header parameter ([#307](https://github.com/AlphaJack/honig/pull/307))
- Refuse a server for two scopes that are one variant of the scope enum ([#305](https://github.com/AlphaJack/honig/pull/305))
- Find security requirements by structure, not by key name ([#299](https://github.com/AlphaJack/honig/pull/299))
- Refuse a server for two webhooks or callbacks of one name and method ([#302](https://github.com/AlphaJack/honig/pull/302))
- Refuse a requirement that lists a scheme by name and by URI with different scopes ([#300](https://github.com/AlphaJack/honig/pull/300))
- Refuse a server when a security is not a list ([#295](https://github.com/AlphaJack/honig/pull/295))
- Keep a merged file's security on its component path items and callbacks ([#297](https://github.com/AlphaJack/honig/pull/297))
- Refuse a server when a scheme refers to no scheme ([#296](https://github.com/AlphaJack/honig/pull/296))
- Keep the extra derives and deprecated of an object type ([#263](https://github.com/AlphaJack/honig/pull/263))
- Stop spreading an allOf over a union that is its own branch ([#259](https://github.com/AlphaJack/honig/pull/259))
- Try anyOf branches in variant name order, not document order ([#244](https://github.com/AlphaJack/honig/pull/244))
- Number colliding names by their wire names, not by document order ([#243](https://github.com/AlphaJack/honig/pull/243))
- Refuse two security schemes that name the same Rust item ([#242](https://github.com/AlphaJack/honig/pull/242))
- Refuse to build a checked value that does not write out as JSON ([#235](https://github.com/AlphaJack/honig/pull/235))
- Check minProperties and maxProperties of a struct ([#207](https://github.com/AlphaJack/honig/pull/207))
- Send a multipart part as the contentMediaType of its schema ([#206](https://github.com/AlphaJack/honig/pull/206))
- Follow a ref chain of any length in description checks ([#205](https://github.com/AlphaJack/honig/pull/205))
- Bind a dynamic anchor through any chain of generics ([#204](https://github.com/AlphaJack/honig/pull/204))
- Type a schema nested too deep as a named type instead of any value ([#203](https://github.com/AlphaJack/honig/pull/203))
- Keep the properties of a site that binds a generic ([#198](https://github.com/AlphaJack/honig/pull/198))
- Check contains and dependentRequired without type beside an implied shape ([#183](https://github.com/AlphaJack/honig/pull/183))
- Check an if/then without type: object instead of dropping it ([#181](https://github.com/AlphaJack/honig/pull/181))
- Leave the checks of a type that checks itself to it ([#168](https://github.com/AlphaJack/honig/pull/168))
- Judge unevaluatedProperties with what a reference and the branches evaluate ([#137](https://github.com/AlphaJack/honig/pull/137))
- Type an enum of values of several kinds as any value ([#129](https://github.com/AlphaJack/honig/pull/129))
- Type a $ref beside an extension ([#111](https://github.com/AlphaJack/honig/pull/111))
- Leave out a readOnly property behind a $ref of a request checked whole ([#86](https://github.com/AlphaJack/honig/pull/86))

#### CLI

- **Breaking:** Accept --manifest-path, the flag of cargo ([#1210](https://github.com/AlphaJack/honig/pull/1210))
- Print a handler hint that compiles without a warning ([#1137](https://github.com/AlphaJack/honig/pull/1137))
- Print a handler hint that compiles with the book's imports ([#1095](https://github.com/AlphaJack/honig/pull/1095))
- Hint the parent module of a nested output ([#680](https://github.com/AlphaJack/honig/pull/680))
- Remove the files of an earlier run again ([#571](https://github.com/AlphaJack/honig/pull/571))
- Accept a path dependency on honig without a version ([#500](https://github.com/AlphaJack/honig/pull/500))
- Print every feature that the description needs from init ([#469](https://github.com/AlphaJack/honig/pull/469))
- Accept the caret pin that cargo add writes on a 0.0 version ([#468](https://github.com/AlphaJack/honig/pull/468))

#### Playground

- Place each diagnostic on the line where the parser finds its pointer ([#1082](https://github.com/AlphaJack/honig/pull/1082))
- Take the runtime version from the generator ([#860](https://github.com/AlphaJack/honig/pull/860))
- Polish the page and make its crate compile ([#710](https://github.com/AlphaJack/honig/pull/710))

### Optimized

- Encode a JSON body without the float check when its type holds no float ([#795](https://github.com/AlphaJack/honig/pull/795))
- Read a JSON body once for the checks of a checked type ([#221](https://github.com/AlphaJack/honig/pull/221))
- Answer yes-or-no checks without building an error message ([#211](https://github.com/AlphaJack/honig/pull/211))

#### Runtime

- Decode an array query parameter without a value tree ([#1125](https://github.com/AlphaJack/honig/pull/1125))
- Trim the fixed cost of a request ([#1088](https://github.com/AlphaJack/honig/pull/1088))
- Take the path and query of a request from its parsed URI ([#1025](https://github.com/AlphaJack/honig/pull/1025))
- Parse the query once and refuse text that is not UTF-8 in that parse ([#1023](https://github.com/AlphaJack/honig/pull/1023))
- Share the bytes of a multipart part with the body ([#1007](https://github.com/AlphaJack/honig/pull/1007))
- Parse form-data parts without multer ([#991](https://github.com/AlphaJack/honig/pull/991))
- Encode and decode base64 and quoted-printable with encodify ([#984](https://github.com/AlphaJack/honig/pull/984))
- Drop the box around the future of an operation ([#977](https://github.com/AlphaJack/honig/pull/977))
- Copy a collected body at most once ([#501](https://github.com/AlphaJack/honig/pull/501))
- Decide each union variant once per value ([#452](https://github.com/AlphaJack/honig/pull/452))
- Read a form's fields in one pass, in their order ([#268](https://github.com/AlphaJack/honig/pull/268))
- Check a date-time in one pass over its fixed part ([#1228](https://github.com/AlphaJack/honig/pull/1228))
- Test the characters of a URI against a set of bits ([#1230](https://github.com/AlphaJack/honig/pull/1230))
- Check a uuid text without an early exit, 7.5x faster ([#1207](https://github.com/AlphaJack/honig/pull/1207))
- Build the request target without copying the path ([#1199](https://github.com/AlphaJack/honig/pull/1199))
- Trim only spaces and tabs around a media type ([#1190](https://github.com/AlphaJack/honig/pull/1190))
- Check a header value once and never copy it ([#1188](https://github.com/AlphaJack/honig/pull/1188))
- Find the fields of a buffered SSE event in one scan ([#1172](https://github.com/AlphaJack/honig/pull/1172))
- Add a query API key without writing and parsing the whole URI again ([#1148](https://github.com/AlphaJack/honig/pull/1148))
- Move the late attributes of an XML element into its start tag at once ([#1142](https://github.com/AlphaJack/honig/pull/1142))
- Check the UTF-8 of an SSE event a word at a time ([#1140](https://github.com/AlphaJack/honig/pull/1140))
- Decode a wide XML element through the tree in linear time ([#1133](https://github.com/AlphaJack/honig/pull/1133))
- Decode a wide XML element in linear time ([#1126](https://github.com/AlphaJack/honig/pull/1126))
- Hash unique items without a value tree ([#1096](https://github.com/AlphaJack/honig/pull/1096))
- Write an XML element in one pass ([#1103](https://github.com/AlphaJack/honig/pull/1103))
- Decode JSON text of every type with one reader ([#1069](https://github.com/AlphaJack/honig/pull/1069))
- Parse the fields of each event once ([#1059](https://github.com/AlphaJack/honig/pull/1059))
- Find the end of an event a line at a time ([#1058](https://github.com/AlphaJack/honig/pull/1058))
- Allocate less for a scoped request ([#1047](https://github.com/AlphaJack/honig/pull/1047))
- Inline the small functions of the request path ([#1043](https://github.com/AlphaJack/honig/pull/1043))
- Read the quality of an Accept range without an allocation ([#1042](https://github.com/AlphaJack/honig/pull/1042))
- Copy each credential once while checking the security of a request ([#1039](https://github.com/AlphaJack/honig/pull/1039))
- Hash each item of a uniqueItems stream as its canonical JSON is written ([#1029](https://github.com/AlphaJack/honig/pull/1029))
- Decode the text of an SSE event from UTF-8 once ([#1036](https://github.com/AlphaJack/honig/pull/1036))
- Write CDATA text without a copy ([#1035](https://github.com/AlphaJack/honig/pull/1035))
- Copy no element name and build no index for a small XML element ([#1032](https://github.com/AlphaJack/honig/pull/1032))
- Parse the query for credentials only when a key is in it ([#1015](https://github.com/AlphaJack/honig/pull/1015))
- Decode the percent signs of a parameter in place ([#1011](https://github.com/AlphaJack/honig/pull/1011))
- Write a list parameter into one string ([#1012](https://github.com/AlphaJack/honig/pull/1012))
- Read the fields of an event without a map ([#1013](https://github.com/AlphaJack/honig/pull/1013))
- Format the delimiter of a streamed multipart body once ([#1008](https://github.com/AlphaJack/honig/pull/1008))
- Check UTF-8 with simdutf8 in every build ([#989](https://github.com/AlphaJack/honig/pull/989))
- Decode each part of a multipart stream without a body around it ([#978](https://github.com/AlphaJack/honig/pull/978))
- Parse the clock of an HTTP date without allocating ([#942](https://github.com/AlphaJack/honig/pull/942))
- Carry the wide event in the matched operation, one extension fewer per request ([#937](https://github.com/AlphaJack/honig/pull/937))
- Keep only the bytes of each piece a ureq response reads ([#798](https://github.com/AlphaJack/honig/pull/798))
- Write an f32 of an XML body in one pass ([#797](https://github.com/AlphaJack/honig/pull/797))
- Reserve a downloaded body for its stated length ([#504](https://github.com/AlphaJack/honig/pull/504))
- Buffer a request body of unknown length once at its full size ([#415](https://github.com/AlphaJack/honig/pull/415))

#### Generator

- **Breaking:** Derive only the serde trait that a one-sided module calls ([#1136](https://github.com/AlphaJack/honig/pull/1136))
- Write a default object or list as a Rust value ([#1231](https://github.com/AlphaJack/honig/pull/1231))
- Decode a server request body without cloning it ([#1147](https://github.com/AlphaJack/honig/pull/1147))
- Print a module one item at a time ([#1119](https://github.com/AlphaJack/honig/pull/1119))
- Send a static Accept header without checking it per request ([#1063](https://github.com/AlphaJack/honig/pull/1063))
- Parse the target of a client request once ([#1062](https://github.com/AlphaJack/honig/pull/1062))
- Find the literals of the generated code a byte at a time ([#1060](https://github.com/AlphaJack/honig/pull/1060))
- Find the twin of each checked type in one map ([#1027](https://github.com/AlphaJack/honig/pull/1027))
- Write a PascalCase name into one string ([#835](https://github.com/AlphaJack/honig/pull/835))
- Build pointers in one allocation and group digits on the syntax tree ([#833](https://github.com/AlphaJack/honig/pull/833))
- Find twin types twice and only compute again the keys that change ([#825](https://github.com/AlphaJack/honig/pull/825))
- Collect the names of only the module root when listing re-exports ([#517](https://github.com/AlphaJack/honig/pull/517))
- Number a taken name without capitalizing it again ([#458](https://github.com/AlphaJack/honig/pull/458))
- Look up the twin of a type by index ([#325](https://github.com/AlphaJack/honig/pull/325))
- Count a oneOf branch of required names by its names ([#286](https://github.com/AlphaJack/honig/pull/286))
- Find the kinds of every type in constant time per lookup ([#282](https://github.com/AlphaJack/honig/pull/282))
- Check the keywords beside an implied shape on the decoded text ([#276](https://github.com/AlphaJack/honig/pull/276))
- Write a tagged union branch whose tag is a const without a value tree ([#256](https://github.com/AlphaJack/honig/pull/256))
- Leave a generated file alone when its text is unchanged ([#241](https://github.com/AlphaJack/honig/pull/241))
- Decode the subschemas of a check from one borrowed buffer of the value ([#194](https://github.com/AlphaJack/honig/pull/194))
- Find twin types by the hash of their key ([#145](https://github.com/AlphaJack/honig/pull/145))
- Hold a property that two allOf members declare as the allOf of both ([#110](https://github.com/AlphaJack/honig/pull/110))
- Type a one-value enum as a constant ([#108](https://github.com/AlphaJack/honig/pull/108))
- Count the branches of a oneOf in its union ([#107](https://github.com/AlphaJack/honig/pull/107))
- Judge an anyOf by its variants ([#106](https://github.com/AlphaJack/honig/pull/106))
- Find the JSON kind of each type once when emitting ([#135](https://github.com/AlphaJack/honig/pull/135))
- Keep the JSON kind of each type once it is final ([#134](https://github.com/AlphaJack/honig/pull/134))
- Find which types hold a decimal once per description ([#132](https://github.com/AlphaJack/honig/pull/132))
- Keep each schema that a whole check reaches once per module ([#89](https://github.com/AlphaJack/honig/pull/89))

#### CLI

- Allocate with a faster allocator ([#836](https://github.com/AlphaJack/honig/pull/836))
- Emit and print the files of a module in parallel ([#834](https://github.com/AlphaJack/honig/pull/834))

#### Playground

- Generate a fresh crate once ([#823](https://github.com/AlphaJack/honig/pull/823))

### Changed

- **Breaking:** Name the checked text of a format `*Str` and re-export it beside the types ([#284](https://github.com/AlphaJack/honig/pull/284))
- **Breaking:** Rename violation locations, results and primitive shapes as OAS and Rust do ([#283](https://github.com/AlphaJack/honig/pull/283))
- **Breaking:** Give a decoded request no status instead of status 0 ([#251](https://github.com/AlphaJack/honig/pull/251))

#### Runtime

- **Breaking:** Name the public constructors and accessors for what they return ([#1213](https://github.com/AlphaJack/honig/pull/1213))
- **Breaking:** Give each error, security and builder type one name ([#1209](https://github.com/AlphaJack/honig/pull/1209))
- **Breaking:** Check the status of a range or default response against one list ([#1161](https://github.com/AlphaJack/honig/pull/1161))
- **Breaking:** Rename the error types after RFC 9457 and the client ([#226](https://github.com/AlphaJack/honig/pull/226))
- **Breaking:** Drop the JSON Schema interpreter ([#179](https://github.com/AlphaJack/honig/pull/179))
- **Breaking:** Rename the mail and host name types EmailText and HostnameText ([#126](https://github.com/AlphaJack/honig/pull/126))
- **Breaking:** Check a CIDR block without ipnet ([#112](https://github.com/AlphaJack/honig/pull/112))
- **Breaking:** Name the response of a stream method that is read whole Streamed::Whole ([#104](https://github.com/AlphaJack/honig/pull/104))
- **Breaking:** Rename the conditional-request validators and the format types ([#94](https://github.com/AlphaJack/honig/pull/94))
- **Breaking:** Return the client's address of a request with client_addr, which replaces peer ([#1290](https://github.com/AlphaJack/honig/pull/1290))

#### Generator

- **Breaking:** Take a query or header value by name, with path parameters and the body by position ([#1239](https://github.com/AlphaJack/honig/pull/1239))
- **Breaking:** Take a lone required value by position only for a path parameter or the body ([#1232](https://github.com/AlphaJack/honig/pull/1232))
- **Breaking:** Name each generated token call after what it exchanges ([#1217](https://github.com/AlphaJack/honig/pull/1217))
- **Breaking:** Name the generated handler request and error response after their types ([#1216](https://github.com/AlphaJack/honig/pull/1216))
- **Breaking:** Call the honig library by its path and drop runtime.rs ([#409](https://github.com/AlphaJack/honig/pull/409))
- **Breaking:** Drop the JSON Schema interpreter of the generator ([#214](https://github.com/AlphaJack/honig/pull/214))
- **Breaking:** Check a closed tuple once, by its Rust tuple type ([#196](https://github.com/AlphaJack/honig/pull/196))

## [0.0.3](https://github.com/AlphaJack/honig/compare/v0.0.2...v0.0.3) - 2026-11-18

### Added

#### Generator

- Warn that a pattern beside a typed format is not checked ([#78](https://github.com/AlphaJack/honig/pull/78))

### Fixed

#### Runtime

- Check decimal ranges and multipleOf exactly on decimal text ([#77](https://github.com/AlphaJack/honig/pull/77))
- Name the field of a form body that does not decode ([#79](https://github.com/AlphaJack/honig/pull/79))

#### Generator

- Find the kind and size of each type once ([#84](https://github.com/AlphaJack/honig/pull/84))
- Hold decimal128 to the limits of IEEE 754 decimal128 ([#82](https://github.com/AlphaJack/honig/pull/82))
- Put each schema that a whole check reaches in $defs once ([#81](https://github.com/AlphaJack/honig/pull/81))
- Print the body of a generated macro as items ([#80](https://github.com/AlphaJack/honig/pull/80))
- Check integer bounds and multipleOf exactly ([#76](https://github.com/AlphaJack/honig/pull/76))
- Check a cycle past the depth limit and warn where a whole schema stops ([#75](https://github.com/AlphaJack/honig/pull/75))
- Key a cycle of a schema checked whole by its pointer ([#74](https://github.com/AlphaJack/honig/pull/74))
- Rewrite the $ref of a property named default, enum or example ([#73](https://github.com/AlphaJack/honig/pull/73))
- Let a binary that denies allow_attributes take the generated code ([#71](https://github.com/AlphaJack/honig/pull/71))

## [0.0.2](https://github.com/AlphaJack/honig/compare/v0.0.1...v0.0.2) - 2026-11-17

### Added

#### Runtime

- Export tower's Service trait ([#36](https://github.com/AlphaJack/honig/pull/36))

#### CLI

- Add mod_rs to write the root of a module beside its folder ([#40](https://github.com/AlphaJack/honig/pull/40))

### Fixed

#### Runtime

- Validate the text of a library type in each item of a streamed request ([#53](https://github.com/AlphaJack/honig/pull/53))
- Validate the address of a CIDR block as ipv4 and ipv6 do ([#42](https://github.com/AlphaJack/honig/pull/42))
- Decode JSON as deep in debug builds as in release ([#37](https://github.com/AlphaJack/honig/pull/37))
- Name the field of the closest branch when no union branch matches ([#31](https://github.com/AlphaJack/honig/pull/31))

#### Generator

- Validate the text of a library type in a request parameter or body ([#51](https://github.com/AlphaJack/honig/pull/51))
- Validate the text of a library type in a union branch or a newtype of a request ([#44](https://github.com/AlphaJack/honig/pull/44))
- Validate the text of a library type in a field before the library reads it ([#43](https://github.com/AlphaJack/honig/pull/43))
- Resolve a pointer only through RFC 6901 array indexes ([#39](https://github.com/AlphaJack/honig/pull/39))
- Keep the offset of format: time in runtime::FullTime ([#38](https://github.com/AlphaJack/honig/pull/38))
- Leave a body of your own type to that type ([#34](https://github.com/AlphaJack/honig/pull/34))
- Keep each file's servers on a shared path ([#25](https://github.com/AlphaJack/honig/pull/25))

### Optimized

#### Runtime

- Look up only the keywords a schema object holds ([#33](https://github.com/AlphaJack/honig/pull/33))

## [0.0.1](https://github.com/AlphaJack/honig/releases/tag/v0.0.1) - 2026-11-16

### Added

- Publish honig

### Fixed

- Join refs with / on Windows and repair CI ([#1](https://github.com/AlphaJack/honig/pull/1))
