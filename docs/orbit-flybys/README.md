# Orbit flybys

Small ambient passes for the 2.5D orbit. Open `preview.html` to see them over the real orbit engine. Nothing in the app uses them yet.

- `src/lib/orbit25/flybys.ts`: sprites, dark and light colours, paths, trails, timing and the one-at-a-time scheduler (`FlybyTraffic`)
- `preview.ts`, `template.html`: source of the preview. Rebuild with `bun docs/orbit-flybys/build.mjs`

## Rules the art relies on

- Flybys draw behind every planet, bot, sign and Roger. They have no hit target and no tooltip.
- One at a time, 25–70 s apart. Gaps are 1.6× longer while a thread is waiting and 2.5× longer in the light orbit style, which only gets the sky set.
- Routes start clear of waiting bots. If a turning planet carries one close, the flyby fades to 12%.
- No launches while the user is hovering, has a planet in focus or has a card open. One already passing dims.
- No sprite uses a crew bot outline or a sign colour.
- With reduced motion on, do not call `step` or `draw`.

## Wiring into `OrbitEngine`

`preview.ts` does all of this from outside the engine, so copy its `scene()`.

1. Keep one `FlybyTraffic` on the engine.
2. In `step(dt)`, after the stage and bots update, call `traffic.step(dt, scene)` with real `dt`, not `dt * flow`.
3. At the end of `paintSky()`, call `traffic.draw('sky', …)`. The light style returns early from `paintSky()`, so draw before that return as well.
4. At the end of `paintShadows()`, call `traffic.draw('over', …)`.
5. Add `traffic.needsEveryFrame` to `isBusy`, or shooting stars judder.
6. In the scene, set:
   - `insetLeft` and `insetRight` to `view.sideInset`, using the larger of `sideInset` and `coverRight` on the right
   - `waiting` to the positions of bots with a sign, plus Roger when `hasReply` is true
   - `isHeld` to true when a thread or planet is hovered, a planet is focused, or `coverRight > 0`
   - `floorHalfWidth` and `floorHalfHeight` to 0 in the light style, where no floor is painted
