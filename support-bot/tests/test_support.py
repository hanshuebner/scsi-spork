"""The service against a stand-in for the Claude API: real HTTP and the real
SDK on both sides, with scripted session events."""

import asyncio
import contextlib
import json
import re
import socket
import subprocess
from pathlib import Path

import anthropic
import httpx2
import pytest
import uvicorn
from starlette.applications import Starlette
from starlette.responses import JSONResponse, StreamingResponse
from starlette.routing import Route

from spork_support.app import Config, create_app
from spork_support.report import InvalidReport, Report, without_passwords
from spork_support.texts import language

ROOT = Path(__file__).parents[2]
ANNA = {"OIDC_CLAIM_sub": "17"}
BERT = {"OIDC_CLAIM_sub": "18"}
NOW = "2026-12-16T12:00:00Z"
FORM = {
    "board": "v2 Desktop",
    "module": "Pico",
    "firmware": "0.1.8",
    "host": "Philips P2000C",
    "problem": "Es bootet nicht",
    "log": "scsi-spork 0.1.8\nselection by None ended with Parity",
    "config": '[wifi]\npassword = "geheim"\n',
    "settings": "[web]\nhostname = \"lab\"\n",
    "consent_anthropic": True,
    "consent_checked": True,
}


class FakeClaude:
    """The endpoints the service uses. `script(event)` is called for every
    event the client sends and returns the events that follow it."""

    def __init__(self, script):
        self.script = script
        self.history = []
        self.streams = []
        self.files = {}
        self.created = None
        self.sent = []
        self.deleted = []
        self.drop_streams = 0
        self.status = "idle"
        self.app = Starlette(
            routes=[
                Route("/v1/files", self.upload, methods=["POST"]),
                Route("/v1/sessions", self.create, methods=["POST"]),
                Route("/v1/sessions/{id}", self.retrieve),
                Route("/v1/sessions/{id}", self.delete, methods=["DELETE"]),
                Route("/v1/sessions/{id}/events", self.send, methods=["POST"]),
                Route("/v1/sessions/{id}/events", self.list),
                Route("/v1/sessions/{id}/events/stream", self.stream),
            ]
        )

    def emit(self, event):
        if not event["type"].startswith("event_"):
            event = {"id": f"sevt_{len(self.history)}", "processed_at": NOW, **event}
            self.history.append(event)
        for q in self.streams:
            q.put_nowait(event)

    def take(self, event):
        self.sent.append(event)
        self.emit(event)
        if event["type"] == "user.interrupt":
            self.status = "idle"
        for e in self.script(event):
            self.emit(e)

    async def upload(self, request):
        data = await request.body()
        file_id = f"file_{len(self.files)}"
        self.files[file_id] = data.decode()
        return JSONResponse(
            {"id": file_id, "type": "file", "filename": "x", "mime_type": "text/plain",
             "size_bytes": 1, "created_at": NOW, "downloadable": False}
        )

    async def create(self, request):
        self.created = await request.json()
        for event in self.created["initial_events"]:
            self.take(event)
        return JSONResponse({"id": "sesn_1", "type": "session", "status": "running"})

    async def retrieve(self, request):
        return JSONResponse({"id": "sesn_1", "type": "session", "status": self.status})

    async def delete(self, request):
        if self.status == "running":
            return JSONResponse({"type": "error", "error": {"type": "x", "message": "running"}}, 400)
        self.deleted.append(request.path_params["id"])
        return JSONResponse({"id": "sesn_1", "type": "session_deleted"})

    async def send(self, request):
        for event in (await request.json())["events"]:
            self.take(event)
        return JSONResponse({"data": []})

    async def list(self, request):
        return JSONResponse({"data": self.history, "next_page": None})

    async def stream(self, request):
        assert request.query_params.getlist("event_deltas[]") == ["agent.message"]
        queue = asyncio.Queue()
        self.streams.append(queue)
        drop = self.drop_streams > 0
        self.drop_streams -= 1

        async def lines():
            try:
                yield ": open\n\n"
                while not drop:
                    event = await queue.get()
                    yield f"event: {event['type']}\ndata: {json.dumps(event)}\n\n"
            finally:
                self.streams.remove(queue)

        return StreamingResponse(lines(), media_type="text/event-stream")


@contextlib.asynccontextmanager
async def serve(app):
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    server = uvicorn.Server(uvicorn.Config(app, log_level="warning", timeout_graceful_shutdown=1))
    task = asyncio.create_task(server.serve(sockets=[s]))
    while not server.started:
        await asyncio.sleep(0.01)
    try:
        yield f"http://127.0.0.1:{s.getsockname()[1]}"
    finally:
        server.should_exit = True
        await task


@pytest.fixture(scope="session")
def checker():
    subprocess.run(
        ["cargo", "build", "-q", "-p", "spork-cli", "--bin", "spork-config-check"], cwd=ROOT, check=True
    )
    meta = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=ROOT, check=True, capture_output=True,
    )
    return json.loads(meta.stdout)["target_directory"] + "/debug/spork-config-check"


@pytest.fixture
def run(tmp_path, checker):
    """Runs a test body with a browser's client and the stand-in."""

    def runner(script, test, **settings):
        async def main():
            fake = FakeClaude(script)
            config = Config(
                agent_id="agent_1", environment_id="env_1",
                database=str(tmp_path / "chats.sqlite3"), checker=checker, **settings,
            )
            async with serve(fake.app) as api:
                client = anthropic.AsyncAnthropic(api_key="test", base_url=api, max_retries=0)
                async with serve(create_app(config, client)) as url:
                    async with httpx2.AsyncClient(base_url=url, timeout=15, headers=ANNA) as browser:
                        await asyncio.wait_for(test(browser, fake), 30)

        asyncio.run(main())

    return runner


def says(text):
    return {"type": "agent.message", "content": [{"type": "text", "text": text}]}


def idle(reason="end_turn", **more):
    return {"type": "session.status_idle", "stop_reason": {"type": reason, **more}}


RUNNING = {"type": "session.status_running"}


async def chat_until(browser, chat, *statuses, after=0):
    """What the page receives up to one of `statuses`."""
    got = []
    async with browser.stream("GET", f"/api/chats/{chat}/events") as answer:
        assert answer.status_code == 200
        async for line in answer.aiter_lines():
            got.append(json.loads(line))
            items = [m for m in got if m["type"] == "item"]
            if got[-1].get("status") in statuses and len(items) > after:
                return got
    raise AssertionError(f"the stream ended: {got}")


def texts(got, role):
    return [m["text"] for m in got if m["type"] == "item" and m["role"] == role]


async def start(browser, **changes):
    answer = await browser.post("/api/chats", json=FORM | changes)
    assert answer.status_code == 201, answer.text
    return answer.json()["chat"]


def test_report_opens_a_session_and_the_answer_reaches_the_page(run):
    async def test(browser, fake):
        chat = await start(browser)
        created = fake.created
        assert created["agent"] == "agent_1" and created["environment_id"] == "env_1"
        assert created["async_tools"] == {"type": "enabled"}
        assert created["budget"]["max_list_cost"] == {"amount": "300", "currency": "USD"}
        paths = [r["mount_path"] for r in created["resources"]]
        assert paths == ["/workspace/scsi-spork", "/report/log.txt", "/report/config.txt", "/report/settings.txt"]
        everything = json.dumps(created) + "".join(fake.files.values())
        assert "lastlog.txt: not supplied" in everything
        assert "OIDC" not in everything and '"17"' not in everything
        assert "geheim" not in everything and "ended with Parity" in everything
        got = await chat_until(browser, chat, "idle")
        assert texts(got, "assistant") == ["Parität"]
        (report,) = texts(got, "user")
        assert "Philips P2000C" in report and "/mnt/" not in report

    run(lambda e: [RUNNING, says("Parität"), idle()], test)


def test_a_configuration_is_checked_with_the_firmware_parser(run):
    def script(event):
        if event["type"] == "user.message":
            text = "[system]\nenable-partiy = false\n"
            return [
                RUNNING,
                {"type": "agent.custom_tool_use", "name": "check_config",
                 "input": {"format": "toml", "text": text}, "evaluated_permission": "allow"},
                idle("requires_action", event_ids=["sevt_2"]),
            ]
        return [says("done"), idle()]

    async def test(browser, fake):
        await chat_until(browser, await start(browser), "idle")
        results = [e for e in fake.sent if e["type"] == "user.custom_tool_result"]
        assert len(results) == 1 and not results[0]["is_error"]
        assert results[0]["custom_tool_use_id"] == "sevt_2"
        assert "did you mean enable-parity" in results[0]["content"][0]["text"]

    run(script, test)


def test_bad_tool_input_is_reported_to_the_agent(run):
    def script(event):
        if event["type"] == "user.message":
            return [{"type": "agent.custom_tool_use", "name": "check_config",
                     "input": {"format": "xml"}, "evaluated_permission": "allow"}]
        return [idle()]

    async def test(browser, fake):
        await chat_until(browser, await start(browser), "idle")
        assert fake.sent[-1]["is_error"]

    run(script, test)


def test_calls_that_need_approval_are_denied_and_denied_calls_not_run(run):
    def script(event):
        if event["type"] == "user.message":
            return [
                {"type": "agent.custom_tool_use", "name": "check_config",
                 "input": {"format": "toml", "text": ""}, "evaluated_permission": "deny"},
                {"type": "agent.tool_use", "name": "bash", "input": {}, "evaluated_permission": "ask"},
            ]
        return [idle()]

    async def test(browser, fake):
        await chat_until(browser, await start(browser), "idle")
        assert [(e["type"], e.get("result")) for e in fake.sent[1:]] == [("user.tool_confirmation", "deny")]

    run(script, test)


def test_conversation_goes_on_with_an_attached_log(run):
    count = iter(range(10))

    async def test(browser, fake):
        chat = await start(browser)
        await chat_until(browser, chat, "idle")
        answer = await browser.post(
            f"/api/chats/{chat}/messages",
            json={"text": "Neues Log", "name": "log.txt", "file": "new lines"},
        )
        assert answer.status_code == 202
        got = await chat_until(browser, chat, "idle", after=3)
        assert texts(got, "assistant") == ["answer 0", "answer 1"]
        assert texts(got, "user")[1] == "Neues Log\n\n[log.txt]"
        assert "new lines" in fake.sent[-1]["content"][1]["text"]

    run(lambda e: [RUNNING, says(f"answer {next(count)}"), idle()], test)


def test_text_shows_while_it_is_written_and_lost_streams_resume(run):
    async def test(browser, fake):
        fake.drop_streams = 1
        chat = await start(browser)

        async def write():
            while not fake.streams or fake.drop_streams > 0:
                await asyncio.sleep(0.01)
            await asyncio.sleep(0.2)
            fake.emit({"type": "event_start", "event": {"type": "agent.message", "id": "sevt_9"}})
            fake.emit({"type": "event_delta", "event_id": "sevt_9", "delta": {
                "type": "content_delta", "index": 0, "content": {"type": "text", "text": "Hal"}}})
            fake.emit({"id": "sevt_9", **says("Hallo")})
            fake.emit(idle())

        writing = asyncio.create_task(write())
        got = await chat_until(browser, chat, "idle")
        await writing
        assert {"type": "delta", "id": "sevt_9", "text": "Hal"} in got
        assert texts(got, "assistant") == ["Hallo"]

    run(lambda e: [RUNNING], test)


@pytest.mark.parametrize(
    "end, status",
    [
        (idle("budget_reached"), "limit"),
        (idle("retries_exhausted"), "error"),
        ({**idle(), "stop_details": {"type": "refusal"}}, "refused"),
        ({"type": "session.status_terminated"}, "ended"),
    ],
)
def test_other_ends_of_a_turn(run, end, status):
    async def test(browser, fake):
        await chat_until(browser, await start(browser), status)

    run(lambda e: [end], test)


@pytest.mark.parametrize("consent", ["consent_anthropic", "consent_checked"])
@pytest.mark.parametrize("value", [False, "on", None])
def test_nothing_is_sent_without_each_consent(run, consent, value):
    async def test(browser, fake):
        answer = await browser.post("/api/chats", json=FORM | {consent: value})
        assert answer.status_code == 422
        assert fake.created is None and not fake.files

    run(lambda e: [], test)


def test_limits_per_account_count_deleted_conversations(run):
    async def test(browser, fake):
        await start(browser)
        chat = await start(browser)
        assert (await browser.delete(f"/api/chats/{chat}")).status_code == 200
        answer = await browser.post("/api/chats", json=FORM)
        assert answer.status_code == 429 and "several" in answer.json()["error"]
        assert (await browser.post("/api/chats", json=FORM, headers=BERT)).status_code == 201

    run(lambda e: [idle()], test, daily_chats_per_user=2)


def test_daily_limit_for_everyone(run):
    async def test(browser, fake):
        await start(browser)
        answer = await browser.post("/api/chats", json=FORM, headers=BERT)
        assert answer.status_code == 429 and "today" in answer.json()["error"]

    run(lambda e: [idle()], test, daily_chats=1)


def test_conversations_belong_to_their_account(run):
    async def test(browser, fake):
        chat = await start(browser)
        (entry,) = (await browser.get("/api/chats")).json()["chats"]
        assert entry["id"] == chat and entry["title"] == "Es bootet nicht"
        assert (await browser.get("/api/chats", headers=BERT)).json() == {"chats": []}
        path = f"/api/chats/{chat}"
        assert (await browser.get(f"{path}/events", headers=BERT)).status_code == 404
        assert (await browser.post(f"{path}/messages", json={"text": "x"}, headers=BERT)).status_code == 404
        assert (await browser.delete(path, headers=BERT)).status_code == 404
        assert not fake.deleted

    run(lambda e: [idle()], test)


def test_the_api_needs_an_account_and_json(run):
    async def test(browser, fake):
        del browser.headers["OIDC_CLAIM_sub"]
        assert (await browser.get("/api/chats")).status_code == 401
        assert (await browser.post("/api/chats", json=FORM)).status_code == 401
        assert (await browser.get("/api/chats/x/events")).status_code == 401
        plain = {"Content-Type": "text/plain", **ANNA}
        answer = await browser.post("/api/chats", content=json.dumps(FORM), headers=plain)
        assert answer.status_code == 415
        assert (await browser.post("/api/chats", content=b"[", headers=ANNA | {"Content-Type": "application/json"})).status_code == 400
        assert fake.created is None

    run(lambda e: [], test)


def test_deletion_stops_a_running_session_and_removes_it(run):
    async def test(browser, fake):
        fake.status = "running"
        chat = await start(browser)
        assert (await browser.delete(f"/api/chats/{chat}")).status_code == 200
        assert fake.sent[-1] == {"type": "user.interrupt"}
        assert fake.deleted == ["sesn_1"]
        assert (await browser.get("/api/chats")).json() == {"chats": []}

    run(lambda e: [RUNNING] if e["type"] == "user.message" else [], test)


def test_old_conversations_are_deleted(run):
    # The first look for old conversations is at the start, so a row from
    # before it is needed.
    run(lambda e: [idle()], lambda browser, fake: start(browser))

    async def later(browser, fake):
        for _ in range(100):
            if fake.deleted:
                break
            await asyncio.sleep(0.05)
        assert fake.deleted == ["sesn_1"]
        assert (await browser.get("/api/chats")).json() == {"chats": []}

    run(lambda e: [idle()], later, retention_days=0)


@pytest.mark.parametrize("lang, other, days", [("en", "de", "90 days"), ("de", "en", "90 Tage")])
def test_pages_are_in_one_language(run, lang, other, days):
    async def test(browser, fake):
        pages = {}
        for path in ("/", "/privacy", "/help"):
            page = await browser.get(path, headers={"Accept-Language": f"{lang},{other};q=0.5"})
            assert page.status_code == 200 and "{{" not in page.text
            assert "script-src 'self'" in page.headers["content-security-policy"]
            # The page's language, and the other one only in the link to it.
            assert f'<html lang="{lang}">' in page.text
            assert re.findall(r' lang="(\w+)"', page.text) == [lang, other]
            pages[path] = page.text
            for link in re.findall(r'(?:src|href)="(/static/[^"]+)"', page.text):
                assert (await browser.get(link)).status_code == 200
        assert "index.php?register/" in pages["/"]
        assert all("Anthropic" in text for text in pages.values())
        assert days in pages["/privacy"]
        assert all("notices.js" in text for text in pages.values())
        assert "data-understood" in pages["/"] and "data-understood" in pages["/help"]
        # The consent comes before the login; the form asks only those who skipped it.
        assert 'id="consent"' in pages["/"] and "entry.js" in pages["/"]
        assert 'id="consent-anthropic"' in pages["/help"]
        assert 'id="checked"' in pages["/"] and 'id="consent-checked"' in pages["/help"]
        assert all("index.php?legal-notice/" in text for text in pages.values())
        assert (await browser.get("/static/texts.js")).status_code == 200

    run(lambda e: [], test)


def test_language_choice_is_kept_and_the_switch_keeps_the_page(run):
    async def test(browser, fake):
        page = await browser.get("/help?chat=abc&lang=de", headers={"Accept-Language": "en"})
        assert '<html lang="de">' in page.text and page.cookies.get("lang") == "de"
        assert 'href="/help?chat=abc&amp;lang=en"' in page.text
        page = await browser.get("/", headers={"Accept-Language": "en"})
        assert '<html lang="de">' in page.text
        answer = await browser.post("/api/chats", json=FORM | {"consent_checked": False})
        assert answer.json()["error"].startswith("Bitte bestätige")

    run(lambda e: [], test)


@pytest.mark.parametrize(
    "header, expected",
    [
        ("de-DE,de;q=0.9,en;q=0.8", "de"),
        ("en-US,en;q=0.9,de;q=0.8", "en"),
        ("fr-FR,fr;q=0.9,de;q=0.5", "de"),
        ("fr", "en"),
        ("de;q=0,en", "en"),
        ("", "en"),
    ],
)
def test_language_from_the_browser(header, expected):
    from starlette.requests import Request

    request = Request({"type": "http", "query_string": b"", "headers": [(b"accept-language", header.encode())]})
    assert language(request) == expected


@pytest.mark.parametrize(
    "text, expected",
    [
        ('password = "a b\\"c" # x', "password = [removed] # x"),
        ("WiFiPassword=two words\nDebug=1", "WiFiPassword=[removed]\nDebug=1"),
        ('{ ssid = "n", password = "p" }', '{ ssid = "n", password = [removed] }'),
        ('password = """\nsecret\n"""\nid = 1', "password = [removed]\nid = 1"),
        ("[web] password is not set", "[web] password is not set"),
    ],
)
def test_passwords_are_removed(text, expected):
    assert without_passwords(text) == expected


def test_report_names_the_field_that_is_missing_or_too_long():
    with pytest.raises(InvalidReport) as missing:
        Report.from_form(FORM | {"firmware": " "})
    assert missing.value.text("en") == "Firmware version: please fill this in."
    assert missing.value.text("de") == "Firmware-Version: bitte ausfüllen."
    with pytest.raises(InvalidReport) as long:
        Report.from_form(FORM | {"log": "x" * 1_000_001})
    assert long.value.text("en").startswith("Log: at most 1000000 characters")
