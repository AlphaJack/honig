//! A browser opens sockets only through its own WebSocket API, which neither sends the handshake as a request nor
//! carries frames in bodies.

compile_error!(
    "the `websockets` feature does not build for wasm32: a browser opens sockets only through its own WebSocket API"
);
