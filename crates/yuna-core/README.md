# yuna-core

The compositor: the event loop, the Wayland protocols, XWayland, the drawing, the captures and the virtual
outputs, behind one interface, `Compositor`. It knows nothing of who drives it.

- Its contracts and limits: [`src/lib.rs`](src/lib.rs).
- How it fits with the rest: [ARCHITECTURE](../../docs/ARCHITECTURE.md#the-headless-compositor).
- Its rules: [the core, and what is built around it](../../docs/rules/core.md).
- Every part of Yuna: [the map](../../README.md#the-parts).
