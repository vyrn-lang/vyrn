// A transcription of bench/harness/vyrn/itempage.vyrn in Vue. N is the first
// argument. The comments that Vue puts between the parts of a page are for the
// browser's half of it, and are taken out before the page is printed.
import { createSSRApp } from "vue";
import { renderToString } from "vue/server-renderer";
import ItemTable from "./ItemTable.mjs";

const items = [];
for (let id = 0; id < 200; id++) {
  items.push({ id, name: `Item <${(id * 7919) % 1000}> & more`, left: (id * 31) % 7 });
}
let page = "";
for (let i = 0; i < Number(process.argv[2] || 1); i++) {
  page = await renderToString(createSSRApp(ItemTable, { title: `Page ${i}`, items }));
}
console.log(page.replace(/<!--.*?-->/g, ""));
