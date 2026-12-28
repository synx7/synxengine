// For pieces that index grid.ch, grid.co or grid.z themselves: native noise, upstream Grid.
import "./locale.js";
export * from "./kit-upstream.js";

export const { noise2, fbm, clamp } = native;
