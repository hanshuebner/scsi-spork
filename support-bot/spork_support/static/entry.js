// The entry page: the consent to the analysis by Anthropic and the promise
// to check the report come before the login. The browser keeps them until
// they are unticked here; the form in help.html reads them.

import { T } from "./texts.js";
import { handedOver } from "./handover.js";

const boxes = ["consent", "checked"].map((id) => document.querySelector(`#${id}`));
const error = document.querySelector("#consent-error");

for (const box of boxes) {
  box.checked = localStorage.getItem(box.id) === "yes";
  box.addEventListener("change", () => {
    if (box.checked) localStorage.setItem(box.id, "yes");
    else localStorage.removeItem(box.id);
    error.textContent = "";
  });
}

// Someone who has ticked both boxes before goes on to the form, once the
// board's report is kept; "/?consent" shows this page to change them.
if (boxes.every((box) => box.checked) && !new URLSearchParams(location.search).has("consent")) {
  handedOver.then(() => location.replace("/help"));
}

document.querySelector("#login").addEventListener("click", (event) => {
  const missing = boxes.find((box) => !box.checked);
  if (!missing) return;
  event.preventDefault();
  error.textContent = T.consentFirst;
  missing.focus();
});
