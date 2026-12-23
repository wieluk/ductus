// The app's help buttons (Help.qml) lead to headings here: checks them against the built site.
import { readFileSync } from "node:fs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const qml = read("../crates/ductus-qt/qml/Help.qml");
const topics = [...qml.matchAll(/^\s+(\w+): "([\w-]+)#([\w-]+)"/gm)];
if (topics.length === 0) throw new Error("No topics found in Help.qml");

let missing = 0;
for (const [, topic, page, heading] of topics) {
  if (!read(`.vitepress/dist/${page}.html`).includes(`id="${heading}"`)) {
    console.error(`${topic}: no heading #${heading} in ${page}.md`);
    missing += 1;
  }
}
if (missing > 0) process.exit(1);
console.log(`${topics.length} help links lead to a heading.`);
