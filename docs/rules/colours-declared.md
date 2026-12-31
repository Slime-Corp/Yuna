# The colours that programs declare and are told

Concerns: `crates/yuna-core/src/colour`, `crates/yuna-wayland/src/colour.rs`, `crates/yuna-colour/src/description.rs`

Outputs announce their colours and surfaces declare theirs by `color-management-v1`. Nothing is drawn differently yet: how colours are
joined and shown is [ADR-0213](../adr/0213-colours-joined-as-applications-author-them-computed-in-light-the-panel-once-at-the-end.md)'s.

- **Yuna lists what KWin does, less ICC**: parameters, primaries, luminances and the mastering display's; the transfer functions
  `gamma22`, `bt1886`, `st2084_pq`, `hlg`, `ext_linear` and `compound_power_2_4`; the ten named primaries; the perceptual intent. Not `srgb`:
  deprecated since version 2, it had clients of version 1 make a second object for one surface, an error. Not the feature of an extended target volume: with
  it, Mesa turns any description refused into a lost surface. Nor powers as transfer functions, Windows' scRGB and BT.2100. Each addition comes with the
  stage that draws it. Checked by `each_version_lists_kwins_list_and_only_what_it_knows`.
- **What Mesa sends unchecked ends no game.** A zero for a mastering maximum or a light level means unset, mastering primaries that
  describe no colour are dropped, and version 1's further checks of the light levels are not made. Every other rule of the protocol is
  held. Checked by `zeros_mean_unset_and_a_clients_own_description_gives_no_information`,
  `version_1_takes_light_levels_past_the_mastering_display` and `every_protocol_error_ends_its_client_alone`.
- **An HDR output announces its monitor's signal**: PQ over BT.2020, a reference white of 203 cd/m², and the monitor's own volume as the
  target. An SDR one announces gamma 2.2 and sRGB. Checked by `an_hdr_output_announces_the_monitors_volume_and_an_sdr_one_srgb`.
- **A surface had best use the colours of its window's workspace's output**, scrolled into view or not; before its window maps, of the
  seat's focused output. Checked by `a_windows_preferred_description_follows_its_workspaces_output`.
- **What a surface declares applies with its commit**, as its image does, and outlives the description's object. Checked by
  `a_description_waits_with_the_image_it_was_committed_with` and `a_surface_keeps_what_a_description_gone_described`.
- **A description's information is told after the clients' dispatch, never within it**: its last event ends an object that the request just
  made, on which wayland-backend 0.3.17 panics.
- **No count of objects is refused**: the protocol has no way but to end the client ([debt](../debt.md#colours)).

## Not built yet

- **An HDR output's transfer function may become Yuna's own blending space**: Stage 5, with the conversions. Until then it is PQ.

This page was written with M2.15.
