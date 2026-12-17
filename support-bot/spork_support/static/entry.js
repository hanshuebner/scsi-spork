// The entry page: the consent to the analysis by Anthropic comes before the
// login, and holds for this tab (the form in help.html reads it).

import { T } from "./texts.js";

const box = document.querySelector("#consent");
const error = document.querySelector("#consent-error");

box.checked = sessionStorage.getItem("consent") === "anthropic";
box.addEventListener("change", () => {
  if (box.checked) sessionStorage.setItem("consent", "anthropic");
  else sessionStorage.removeItem("consent");
  error.textContent = "";
});

document.querySelector("#login").addEventListener("click", (event) => {
  if (box.checked) return;
  event.preventDefault();
  error.textContent = T.consentFirst;
  box.focus();
});
