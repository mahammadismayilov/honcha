# Decisions

| Date | Decision | Why | Rejected |
| --- | --- | --- | --- |
| 2026-12-10 | Evaluate migrating the UI from GPUI to the Rune framework (anomalyco/rune); plan only, no migration approved. | Rune ships direct equivalents for OpenCopper's hardest surfaces (borderless launcher panel, shared-state multi-window, sketch canvas, headless snapshot testing), and `model.rs`/`native.rs` are already framework-free. But Rune is pre-release (pinned `dev` rev + 5 patch forks), and GPUI 0.1.13 ships working. | Big-bang migration now; switching only the OpenCode desktop client to the Rune app (different product, no code impact). |
| 2026-12-10 | Approved time-boxed Rune spike on branch `spike/rune`. Phase 0 (pinned hello builds headlessly) and Phase 1 (shell + HWND binding + read-only notes, snapshot parity) complete; interactive window checks pending. | Headless evidence de-risked the spike's main unknowns cheaply (titlebar-with-own-controls model, raw-HWND binding, untouched model/native compile). Migration itself stays gated on Phase 1 interactive + Phase 2 criteria. | Full migration before spike exit criteria; touching `main`/GPUI build. |
