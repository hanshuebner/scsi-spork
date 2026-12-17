import { markdown } from "./markdown.js";
import { T } from "./texts.js";

const $ = (s, from = document) => from.querySelector(s);
const report = $("#report");
const reply = $("#reply");
const messages = $("#messages");

const STATUS = T.status;

const chat = new URLSearchParams(location.search).get("chat");
const chatPath = (id) => `/api/chats/${encodeURIComponent(id)}`;


/** Shows an error text, with a link to log in when that is what it takes. */
function showError(place, error) {
  place.textContent = error.login ? T.login : error.message;
  if (error.login) {
    const a = document.createElement("a");
    Object.assign(a, { href: "/help", target: "_blank", textContent: T.logIn });
    place.append(a);
  }
}

async function request(method, path, data) {
  const options = { method, headers: { "Content-Type": "application/json" } };
  if (data) options.body = JSON.stringify(data);
  let answer;
  try {
    answer = await fetch(path, options);
  } catch {
    throw new Error(T.noConnection);
  }
  const result = await answer.json().catch(() => ({}));
  if (answer.ok) return result;
  const error = new Error(result.error ?? T.serverAnswered(answer.status));
  error.login = answer.status === 401;
  throw error;
}

/** Runs `send` for a form: one at a time, with its error shown. */
function onSubmit(form, send) {
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const button = $("button", form);
    const error = $(".error", form);
    error.textContent = "";
    button.disabled = true;
    try {
      await send();
    } catch (e) {
      showError(error, e);
    } finally {
      button.disabled = false;
    }
  });
}

// The form

for (const input of report.querySelectorAll("[data-into]")) {
  input.addEventListener("change", async () => {
    const [file] = input.files;
    if (file) report.elements[input.dataset.into].value = await file.text();
  });
}

// What the board handed over (handover.js).
function fillIn(given) {
  for (const [name, value] of Object.entries(given)) {
    const field = report.elements[name];
    if (!field || !value) continue;
    // A board this page does not list yet still shows what it reported.
    if (field instanceof HTMLSelectElement && ![...field.options].some((o) => o.value === value)) {
      field.add(new Option(value));
    }
    field.value = value;
  }
  $("#filled").hidden = false;
}

// What was ticked on the entry page in this browser (entry.js) counts here; the
// form asks only for what is missing.
const onEntry = { consent_anthropic: "consent", consent_checked: "checked" };
const ticked = (name) => localStorage.getItem(onEntry[name]) === "yes";
for (const name of Object.keys(onEntry)) {
  if (!ticked(name)) continue;
  $(`#${name.replace("_", "-")}`).hidden = true;
  report.elements[name].required = false;
}
$("#consents").hidden = Object.keys(onEntry).every(ticked);

onSubmit(report, async () => {
  const data = Object.fromEntries(new FormData(report));
  for (const name of ["consent_anthropic", "consent_checked"]) data[name] = report.elements[name].checked;
  for (const name of Object.keys(onEntry)) data[name] ||= ticked(name);
  const answer = await request("POST", "/api/chats", data);
  sessionStorage.removeItem("report");
  location.href = `/help?chat=${answer.chat}`;
});

// The account's conversations

async function listChats() {
  const { chats } = await request("GET", "/api/chats");
  $("#earlier").hidden = !chats.length;
  $("#chats").replaceChildren(...chats.map((c) => {
    const link = document.createElement("a");
    link.href = `/help?chat=${c.id}`;
    link.textContent = c.title;
    const day = document.createElement("small");
    day.textContent = new Date(c.created * 1000).toLocaleString();
    const button = document.createElement("button");
    button.className = "plain";
    button.textContent = T.delete;
    button.addEventListener("click", async () => {
      if (!confirm(T.confirmDelete(c.title))) return;
      button.disabled = true;
      button.textContent = T.deleting;
      $("#earlier .error").textContent = "";
      try {
        await request("DELETE", chatPath(c.id));
      } catch (e) {
        showError($("#earlier .error"), e);
      }
      await listChats().catch(() => {});
    });
    const entry = document.createElement("li");
    const text = document.createElement("div");
    text.append(link, day);
    entry.append(text, button);
    return entry;
  }));
}

// The chat

const shown = new Map();

function element(id, role) {
  let e = shown.get(id);
  if (!e) {
    e = { box: document.createElement("article"), draft: "" };
    e.box.className = role;
    messages.append(e.box);
    shown.set(id, e);
  }
  return e;
}

function keepingEnd(change) {
  const page = document.scrollingElement;
  const atEnd = page.scrollHeight - page.scrollTop - page.clientHeight < 80;
  change();
  if (atEnd) page.scrollTop = page.scrollHeight;
}

function setStatus(text, working = false) {
  $("#status").textContent = text;
  $("#status").classList.toggle("working", working);
}

function receive(m) {
  keepingEnd(() => {
    if (m.type === "item") {
      const e = element(m.id, m.role);
      e.complete = true;
      e.box.replaceChildren(markdown(m.text));
    } else if (m.type === "delta") {
      const e = element(m.id, "assistant");
      if (e.complete) return;
      e.draft += m.text;
      e.box.replaceChildren(markdown(e.draft));
    } else if (m.type === "activity") {
      setStatus(`${T.activity[m.activity] ?? T.activity.working}…`, true);
    } else if (m.type === "status") {
      setStatus(STATUS[m.status] ?? "", m.status === "working");
      reply.hidden = m.status === "limit" || m.status === "ended";
    }
  });
}

/** Shows the conversation, through lost connections. */
async function follow() {
  for (;;) {
    try {
      const answer = await fetch(`${chatPath(chat)}/events`);
      if (answer.status === 404) {
        setStatus((await answer.json()).error);
        reply.hidden = true;
        return;
      }
      if (answer.status === 401) {
        showError($("#status"), { login: true });
        await new Promise((r) => window.addEventListener("focus", r, { once: true }));
        continue;
      }
      if (!answer.ok) throw new Error(`status ${answer.status}`);
      // The stream starts with the whole conversation.
      messages.replaceChildren();
      shown.clear();
      const reader = answer.body.pipeThrough(new TextDecoderStream()).getReader();
      let rest = "";
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        const lines = (rest + value).split("\n");
        rest = lines.pop();
        lines.forEach((l) => receive(JSON.parse(l)));
      }
    } catch {
      setStatus(T.connectionLost);
    }
    await new Promise((r) => setTimeout(r, 2000));
  }
}

onSubmit(reply, async () => {
  const [file] = reply.elements.file.files;
  const data = { text: reply.elements.text.value };
  if (file) Object.assign(data, { name: file.name, file: await file.text() });
  await request("POST", `${chatPath(chat)}/messages`, data);
  reply.reset();
});

// Which of the two shows

if (chat) {
  $("#chat").hidden = $("#again").hidden = false;
  setStatus(STATUS.working, true);
  follow();
} else {
  $("#start").hidden = false;
  const given = sessionStorage.getItem("report");
  if (given) fillIn(JSON.parse(given));
  listChats().catch((e) => {
    $("#earlier").hidden = false;
    showError($("#earlier .error"), e);
  });
}
