import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const indexPath = resolve("public/index.html");
const html = readFileSync(indexPath, "utf8");
if (!html.includes("<title>Animus")) {
  throw new Error("web/docs/public/index.html is missing expected title");
}
console.log("[web/docs] check passed");
