// Takes the report of a board whose web page opened this one (WEB-181), and
// keeps it in this tab until the form behind the login shows it.

const FIELDS = ["board", "module", "firmware", "log", "lastlog", "config", "settings"];
const status = document.querySelector("#handover");

function say(text) {
  status.textContent = text;
  status.hidden = false;
}

if (window.opener) {
  const board = window.opener;
  say("Reading the logs and the configuration from your board. Keep the board's page open…");
  window.addEventListener("message", (event) => {
    if (event.source !== board || event.data?.type !== "spork-report") return;
    const given = event.data.report ?? {};
    const report = {};
    for (const name of FIELDS) {
      if (typeof given[name] === "string") report[name] = given[name].slice(0, 1_000_000);
    }
    try {
      sessionStorage.setItem("report", JSON.stringify(report));
      say("Your board's logs and configuration are ready and will be in the form after you log in here, in this tab. They have not been sent anywhere.");
    } catch {
      say("This browser could not keep the files of your board. Please add them in the form yourself.");
    }
  });
  board.postMessage({ type: "spork-help-ready" }, "*");
}
