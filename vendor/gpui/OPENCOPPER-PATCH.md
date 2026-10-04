# OpenCopper's GPUI 0.2.2 changes

This is GPUI 0.2.2 from crates.io under Apache-2.0. Its original license is
`LICENSE-APACHE`. OpenCopper enables the additional `windows-runtime-shaders`
and `windows-full-client-area` features; all other platforms use the upstream rendering paths.

Windows shaders and their shared alpha-correction include are embedded using
`include_str!` and compiled from memory with Windows' `D3DCompile`. This avoids
the upstream debug loader's absolute build-host file paths and also avoids
the upstream release build script's requirement to run on a Windows host.
Release shaders use compiler optimization level 3. No shader source files,
Cargo registry, SDK, or FXC executable are required at app runtime.

The narrow Windows graphics diagnostic API exercises the production device,
DirectWrite, and all 16 shader loader/device-creation paths. Startup dialogs
preserve the complete error chain, and failed native window creation returns
an error instead of unwrapping an absent initialization context.

The full-client-area feature removes the restored window's nonclient resize
insets so its painted surface covers the complete client area. Native
resize hit testing and maximized monitor/taskbar insets are retained. The app
disables acrylic and uses an alpha-composited surface with an opaque interior.
The app does not install a GDI window region: DirectComposition blends the
rounded edge through the existing premultiplied-alpha swap chain. See
Microsoft's documentation for references and the hit-testing tradeoff. A gray outline stays one physical pixel
wide across display scales. The app sends explicit `WM_SYSCOMMAND` messages to the actual HWND for minimize,
maximize/restore, close, and dragging. GPUI native control hit boxes are not used
by the app; mouse presses on the buttons are handled directly.

## Startup work reuse

Runtime shader compilation caches owned immutable bytecode per module/target in
a process-wide synchronized map. No COM blobs or device-bound shader objects are
shared across devices. Compilation failures remain retryable. Adapter probing
returns the validated device/context instead of discarding them and creating a
second device. The graphics diagnostic checks all shader cache entries and
repeats initialization with a fresh device.
