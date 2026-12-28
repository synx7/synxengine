// Prints reference frames of every upstream piece, for `xtask verify`.
//   node tools/golden.mjs <ascii-magic-art checkout> > golden.txt
import { readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const dir = resolve(process.argv[2], "pieces");
for (const file of readdirSync(dir).sort()) {
  const piece = await import(pathToFileURL(join(dir, file)));
  const draw = piece.default();
  for (const t of [0, 0.5, 7.3]) {
    const f = draw(t);
    const text = typeof f === "string" ? f : f.text;
    const color = typeof f === "string" ? f.replace(/[^\n]/gu, " ") : f.color;
    const row = [file.slice(0, -3), t, text, color].map((s) => String(s).replaceAll("\n", "\x01"));
    process.stdout.write(row.join("\t") + "\n");
  }
}
