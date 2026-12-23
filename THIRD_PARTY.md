# Third-party software

OpenCopper's UI and native integration are an independent Rust implementation. No proprietary Copper code, videos, logos, or assets are included in the app.

Core dependencies:

- Rune, rune-kit, and rune-fx — Anomaly (the OpenCode team), MIT. Native GPU-rendered UI framework, pinned by git revision in Cargo.toml (see `LICENSES/Rune-MIT.txt`). Five patched forks are pinned at the same revision in the workspace-root `[patch.crates-io]`: winit (Apache-2.0), wgpu-hal (MIT or Apache-2.0), naga (MIT or Apache-2.0), parley_engine (Apache-2.0 or MIT), sctk-adwaita (MIT).
- windows-rs — Microsoft and contributors, MIT / Apache-2.0.
- image, serde, serde_json, directories, uuid, tempfile, anyhow — their respective contributors, MIT and/or Apache-2.0.
- fs2 — MIT / Apache-2.0.

Full dependency versions are recorded in Cargo.lock. `cargo metadata --locked` contains each package's declared license and source location. The Apache-2.0 license is included under LICENSES. Source and license files for downloaded dependencies are available in the Cargo registry cache.

The Windows executables statically link the Microsoft CRT from the official Windows build SDK. Windows system DLLs, including the shader compiler, are supplied by Windows and are not bundled with the app.
