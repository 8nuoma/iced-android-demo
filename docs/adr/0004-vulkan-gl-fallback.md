# ADR 0004: Vendor a wgpu-hal fence fix and prefer Vulkan with a GL fallback

- Status: Accepted
- Date: 2026-12-11
- Deciders: Android port maintainers
- Scope: `Cargo.toml`, `vendor/wgpu-hal`,
  `wgpu/src/window/compositor.rs`

## Context

Two Android facts collide with upstream defaults:

1. Mali Vulkan drivers fault intermittently when `wait_for_fences` is called
   with `waitAll = false`. The crash surfaces as `libGLES_mali.so` even though
   the app runs Vulkan, because that library also hosts the Vulkan
   implementation (HANDOFF-ALL.md §7.2, §8.2).
2. Some devices expose no usable Vulkan adapter. Probing GL first is misleading
   for the same reason: a GL probe says more about the driver package than about
   the backend the app will use (`wgpu/src/window/compositor.rs:311-318`).

## Decision

- Vendor `wgpu-hal` through `[patch.crates-io]` (`Cargo.toml:268-270`) and change
  every Vulkan fence wait to `waitAll = true`
  (`vendor/wgpu-hal/src/vulkan/instance.rs:1157`,
  `vendor/wgpu-hal/src/vulkan/device.rs:2934`).
- On Android, try `[VULKAN, GL]` one backend at a time; an explicit
  `WGPU_BACKEND` still wins (`wgpu/src/window/compositor.rs:311-326`).
- If every candidate fails, aggregate the failures into `Error::NoBackendFound`
  (`compositor.rs:32-34`, `:340-348`).
- Keep one frame in flight on Android (`compositor.rs:401-403`) and use the
  GL/WebGL2 limit tier for the GL backend (`compositor.rs:170-183`).

## Consequences

- The fence patch must survive every wgpu upgrade. Upgrading wgpu without
  re-vendoring reintroduces the Mali crash.
- The automatic Vulkan→GL downgrade is verified at code level only on the
  reference device, which has Vulkan. The GL branch itself was verified by
  forcing `WGPU_BACKEND=gl` (`backend: Gl`, ES 3.2, 30 s interaction,
  `artifacts/gl-*.png`).
- On Android the rendering fallback is GL, not `iced_tiny_skia`; the upstream
  renderer list in `README.md` is annotated accordingly.
- Divergence from upstream `wgpu-hal` is a recurring maintenance cost, recorded
  here so it is not rediscovered from a crash stack.
