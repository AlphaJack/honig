# Introduction

<img src="assets/favicon.svg" alt="a dripping honeycomb cell" width="64" height="64" align="right">

{{#include ../../../README.md:lead}}

## What you get

`cargo honig generate` writes one Rust module from your description. The module contains three things:

| Part | What it is |
|---|---|
| Types | One Rust type per OpenAPI schema. A constraint such as a `pattern` is part of the type. |
| `Client` | One method per operation. Each method returns one enum variant per declared response. |
| `Api` | A trait with one method per operation. Your server implements it. |

You write the handlers and the calls. Honig writes the code between them: routing, decoding and parsing. It also asks your code to verify credentials, and it writes error responses.

## What the compiler catches

A change to the description is a compile error until your code follows it:

| Change to the description | Compile error |
|---|---|
| A new operation | Your `Api` lacks a method. |
| A new response | A `match` on the response lacks an arm. |
| A new required property | The code that builds the type lacks an argument. |
| A new security scheme | Your `Api` lacks a `verify_` method. |

[Change the API](tutorial-change.md) shows two of these errors.

## Where to start

- New to Honig: follow the tutorial from [Getting started](getting-started.md). It builds the server and the client of a small shop.
- A task in mind: the guides explain one part each. The recipes combine parts into a whole setup.
- A detail to look up: the reference lists every command, setting, feature and format.
