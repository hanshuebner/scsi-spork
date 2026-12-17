// The entry page: the consent to the analysis by Anthropic and the promise
// to check the report come before the login, and hold for this tab (the form
// in help.html reads them).

import { T } from "./texts.js";

const boxes = ["consent", "checked"].map((id) => document.querySelector(`#${id}`));
const error = document.querySelector("#consent-error");

for (const box of boxes) {
  box.checked = sessionStorage.getItem(box.id) === "yes";
  box.addEventListener("change", () => {
    if (box.checked) sessionStorage.setItem(box.id, "yes");
    else sessionStorage.removeItem(box.id);
    error.textContent = "";
  });
}

document.querySelector("#login").addEventListener("click", (event) => {
  const missing = boxes.find((box) => !box.checked);
  if (!missing) return;
  event.preventDefault();
  error.textContent = T.consentFirst;
  missing.focus();
});
