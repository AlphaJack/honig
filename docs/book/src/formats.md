# Format types

This is the lookup table for [String formats](types-formats.md). That page explains how to choose between these types.

Each row shows the type without a type feature and the type with the `uuid`, `url`, `ipnet` and `jiff` features on. The third column is empty for a format that no feature changes. The last column says what the type without a feature accepts:

{{#include generated/formats.md}}

## Times with an offset

`format: time` has an offset, as in `08:30:06+02:00`. No `jiff` time type supports an offset. So the type is always `api::FullTime`, with or without the `jiff` feature. It has each part of the time and of its offset as a plain number.

With `jiff` on, `time()` and `offset()` return the parts as `jiff` types.

## Binary data

`contentEncoding: base64url` gives `api::Base64Url`. It stores bytes and encodes them in the URL-safe alphabet.
