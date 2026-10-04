# Third-party software

OpenCopper's UI and native integration are an independent Rust implementation. No proprietary Copper code, videos, logos, or assets are included in the app.

Core dependencies:

- GPUI 0.2.2 — Zed Industries, Apache-2.0. Vendored with an OpenCopper Windows portability patch; its original license and a description of the changes are under `vendor/gpui`.
- GPUI Component 0.5.1 — Longbridge contributors, Apache-2.0. Provides native text input and Markdown components; its optional webview feature is not enabled.
- windows-rs — Microsoft and contributors, MIT / Apache-2.0.
- image, serde, serde_json, directories, uuid, tempfile, anyhow, env_logger — their respective contributors, MIT and/or Apache-2.0.
- rfd — MIT.
- fs2 — MIT / Apache-2.0.
- raw-window-handle — MIT / Apache-2.0 / Zlib.

Full dependency versions are recorded in Cargo.lock. `cargo metadata --locked` contains each package's declared license and source location. The Apache-2.0 license is included under LICENSES. Source and license files for downloaded dependencies are available in the Cargo registry cache.

The Windows executables statically link the Microsoft CRT from the official Windows build SDK. Windows system DLLs, including the shader compiler, are supplied by Windows and are not bundled with the app.
