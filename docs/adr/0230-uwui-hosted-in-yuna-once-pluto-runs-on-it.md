# 0230. uwui hosted in Yuna once Pluto runs on it

- Status: Accepted; supersedes in part
  [0106](0106-vulkan-alone-and-uwui-hosted-for-what-yuna-draws.md) (when Yuna hosts uwui),
  [0139](0139-stage-2-in-three-gated-parts-2as-path-revised.md) (step 6: uwui's hosting tested against
  a stub) and [0226](0226-a-frame-is-given-to-the-gpu-and-ended-when-it-is-done.md) (when the calls
  that hold the loop are looked at again)
- Date: 2026-12-27

## Context

uwui, the owner's interface framework, will draw Yuna's own interfaces, the share picker first
(ADR-0106). Yuna's side of it, milestone M2.11, was planned in Stage 2a, tested against a stand-in for
uwui and off the stage's gate (ADR-0139).

On 2026-12-27 the owner set uwui's order: Pluto, the client that drives agents, moves onto it on the
desktop, on Android, then on the web; Yuna's first interface comes after
([SlimeEngine's ADR-0399](https://github.com/Slime-Corp/SlimeEngine/blob/main/docs/adr/0399-pluto-on-its-three-platforms-before-the-engines-editor-and-yuna-move-onto-uwui.md)).
It counts some 44 milestones before that, the web's not estimated.

ADR-0226 left to M2.11 the rare calls to the GPU's driver that still hold Yuna's loop, 7 to 38 ms, since
uwui's drawing on the same queue settles who gives it work.

## Decision

The owner chose, on 2026-12-27, **to write Yuna's side only when uwui comes to Yuna**, in Stage 2c, with
the share picker. M2.11 leaves Stage 2a.

- **The contract stands**
  ([SlimeEngine's ADR-0359](https://github.com/HoneySlatt/SlimeEngine/blob/main/docs/adr/0359-the-contract-between-uwui-and-yuna-the-gpu-lent-the-images-and-the-failures.md)):
  its types and its cases are written in uwui's repository without waiting. Yuna's side passes them
  alone, then with uwui, and an ADR says then what changes in ADR-0080, 0106 and 0135.
- **The calls that hold the loop are looked at again at Stage 2b**, where a late frame shows on a real
  screen. So is the cost of importing a dmabuf at each swap.

## Alternatives considered

- **Yuna's side now, against the stand-in**: a fault of the contract is found sooner. But the code
  serves nothing for dozens of milestones, while the renderer under it changes, and no other milestone
  waits for it.
- **Those calls left to uwui's hosting**: the desktop would be used every day with them.

## Consequences

- Stage 2a is one milestone shorter; its gate does not change.
- If Yuna is the owner's desktop before uwui comes, it has no share picker of its own.
- A fault of the contract on Yuna's side is found late.

## Validation and reconsideration

Reviewed reasoning, not measured. Proposed again if the share picker is needed before uwui comes, or if
uwui's order changes.
