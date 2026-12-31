# What clients know of the outputs

Concerns: `crates/yuna-core/src/output_objects.rs`, `crates/yuna-core/src/output_objects`, `crates/yuna-wayland/src/output.rs`

Clients learn the outputs by `wl_output` and `xdg-output`, and each surface which of them it is on. What shows an output's frames is in
[its own page](outputs.md).

- **An object of an output that went stays valid, and says nothing more** once the output's global went too. A client may ask anything of it at any time: it reads that the
  output went later than it goes. Refused: taking such an object for an error, or for something that cannot happen; Smithay did, and any client
  could end Yuna so, ten seconds after an output went. Checked by `an_xdg_output_asked_of_an_output_long_gone_says_nothing`.
- **An output that went is still told whole to a client that binds it late, or asks its `xdg-output`**, for the ten seconds that its global
  outlives it (`RETIRED_GLOBAL_LIFETIME`), so that a client that waits for its description is not stuck. No other protocol's request finds it.
- **An output announces one mode, the one it has**: changes in a loop never grow what each new client is told.
- **A change is ended by `done`, even when only another protocol told one**: an output's colours are taken with it.
- **Xwayland is told the outputs in X11 pixels**, its own units; every other client in logical ones. `wl_output`'s own position alone stays
  logical. Checked by `an_xdg_output_tells_logical_units_or_its_clients`.
- **A surface is told an output once, as it is first shown there, and again when it leaves**; a `wl_output` bound later hears the
  surfaces already there. One that loses its role and lives on is not told that it left ([debt](../debt.md)). Checked by `a_surface_enters_once_its_own_clients_objects_alone`.

This page was written with M2.15.
