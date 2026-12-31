//! Yuna's colour vocabulary: what a surface's or an output's colours mean, as data
//! ([ADR-0186](../../../docs/adr/0186-yuna-colour-made-at-m2-7a-descriptions-and-the-final-steps-shape.md)).
//!
//! This crate is level 1 of the crate map
//! ([ADR-0159](../../../docs/adr/0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md)):
//! pure, with no Wayland object, no state and no `unsafe` code. `yuna`'s `color-management-v1`
//! and `color-representation-v1`
//! modules, the scene and the renderer name its types.
//!
//! - [`description`]: image descriptions, with the protocol's units, the transfer functions and
//!   primaries Yuna lists, and the descriptions Yuna's outputs announce.
//! - [`steps`]: a view's final steps after blending, in their fixed order, and what it blends
//!   into: its primaries, its image's format and its alpha bits.
//! - [`video`]: what a client says of how a video's picture is coded.
//!
//! Nothing here converts a colour: the renderer's shaders (M2.8b) and Stage 5's pipeline read
//! these types.

#![forbid(unsafe_code)]

pub mod description;
pub mod steps;
pub mod video;
