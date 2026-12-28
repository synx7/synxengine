// Stands in for upstream lib/kit.js: the same exports, with the hot ones from src/shim.c.
import "./locale.js";
import * as up from "./kit-upstream.js";
export * from "./kit-upstream.js";

export const { noise2, fbm, clamp } = native;

export class Grid extends native.NativeGrid {}
for (const k of ["inside", "block", "hline", "vline", "box", "fill", "line", "circle", "shade"]) {
  Grid.prototype[k] = up.Grid.prototype[k];
}
