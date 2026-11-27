# Introduction

{{#include ../../../README.md:lead}}

## What you get

`cargo honig generate` writes one Rust module from your description. The module contains three things:

| Part | What it is |
|---|---|
| Types | One Rust type per schema. A constraint such as a `pattern` is part of the type. |
| `Client` | One method per operation. Each method returns one enum variant per declared response. |
| `Api` | A trait with one method per operation. Your server implements it. |

You write the handlers and the calls. honig writes the code between them: routing, decoding and validation. It also verifies credentials and writes error responses.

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

- **New to honig:** follow the tutorial from [Getting started](getting-started.md). It builds the server and the client of a small shop.
- **A task in mind:** the guides explain one part each. The recipes combine parts into a whole setup.
- **A fact to look up:** the reference lists every command, setting, feature and format.

Every Rust example in this book is part of a test of the repository.
