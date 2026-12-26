// A menu at a point of the window. It is a popover with the roles web/vyrn-ui.js reads, which gives it the arrow keys,
// the letters and the focus.

// `items` are {label, keys, act}, or "-" for a line between two groups.
export function openMenu(x, y, items) {
  const menu = document.createElement("div");
  menu.className = "ctxmenu";
  menu.popover = "auto";
  menu.setAttribute("role", "menu");
  for (const it of items) {
    if (it === "-") {
      menu.append(Object.assign(document.createElement("div"), { className: "sep" }));
      continue;
    }
    const b = Object.assign(document.createElement("button"), { type: "button", className: "mi", textContent: it.label });
    b.setAttribute("role", "menuitem");
    if (it.keys) b.append(Object.assign(document.createElement("span"), { className: "mk", textContent: it.keys }));
    b.addEventListener("click", () => {
      // The focus goes back first, so the item may move it.
      menu.hidePopover();
      it.act();
    });
    menu.append(b);
  }
  menu.addEventListener("toggle", (e) => e.newState === "closed" && menu.remove());
  document.body.append(menu);
  menu.showPopover();
  const r = menu.getBoundingClientRect();
  menu.style.left = Math.min(x, innerWidth - r.width - 6) + "px";
  menu.style.top = Math.min(y, innerHeight - r.height - 6) + "px";
}
