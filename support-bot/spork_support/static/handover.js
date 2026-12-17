// Takes the report of a board whose web page opened this one (WEB-181), and
// keeps it in this tab until the form behind the login shows it.

import { T } from "./texts.js";

const FIELDS = ["board", "module", "firmware", "log", "lastlog", "config", "settings"];
const status = document.querySelector("#handover");

function say(text) {
  status.textContent = text;
  status.hidden = false;
}

let done;
// Settles once the board's report is kept, or at once when no board opened this page.
export const handedOver = new Promise((resolve) => (done = resolve));

if (window.opener) {
  const board = window.opener;
  say(T.handover.reading);
  window.addEventListener("message", (event) => {
    if (event.source !== board || event.data?.type !== "spork-report") return;
    const given = event.data.report ?? {};
    const report = {};
    for (const name of FIELDS) {
      if (typeof given[name] === "string") report[name] = given[name].slice(0, 1_000_000);
    }
    try {
      sessionStorage.setItem("report", JSON.stringify(report));
      say(T.handover.ready);
    } catch {
      say(T.handover.failed);
    }
    done();
  });
  board.postMessage({ type: "spork-help-ready" }, "*");
} else {
  done();
}
