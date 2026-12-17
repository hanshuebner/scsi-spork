// The notices about Anthropic, AI and data protection (elements .notice) stay
// hidden once the visitor has ticked "I understand" in one of them; the
// header's link brings them back. Loaded in <head>, so hidden notices never
// flash up.

const KEY = "notices-understood";
const root = document.documentElement;
root.classList.toggle("quiet", localStorage.getItem(KEY) === "1");

document.addEventListener("DOMContentLoaded", () => {
  for (const box of document.querySelectorAll("[data-understood]")) {
    box.addEventListener("change", () => {
      if (!box.checked) return;
      localStorage.setItem(KEY, "1");
      root.classList.add("quiet");
    });
  }
  for (const link of document.querySelectorAll(".notices-back")) {
    link.addEventListener("click", (event) => {
      event.preventDefault();
      localStorage.removeItem(KEY);
      for (const box of document.querySelectorAll("[data-understood]")) box.checked = false;
      root.classList.remove("quiet");
    });
  }
});
