"""The web service: the public entry page, the form and the chat behind the
forum login, and their API. The web server in front does the login and names
the account in a header; see roles/spork_support in vzekc/infra."""

import asyncio
import contextlib
import json
import logging
import os
import secrets
import sqlite3
import time
from dataclasses import dataclass, field
from html import escape
from pathlib import Path
from urllib.parse import urlencode

from anthropic import APIError, AsyncAnthropic, NotFoundError
from starlette.applications import Starlette
from starlette.exceptions import HTTPException
from starlette.requests import Request
from starlette.responses import HTMLResponse, JSONResponse, StreamingResponse
from starlette.routing import Mount, Route
from starlette.staticfiles import StaticFiles

from .conversation import Conversation
from .report import FOLDER, MAX_FILE, MAX_MESSAGE, Report, text_field
from .texts import COOKIE, LANGUAGES, UserError, language

log = logging.getLogger(__name__)

STATIC = Path(__file__).parent / "static"
# The pages, one directory per language.
PAGES = Path(__file__).parent / "pages"
DAY = 24 * 3600
MAX_BODY = 5 * MAX_FILE
HEADERS = {
    "Content-Security-Policy": "default-src 'none'; script-src 'self'; style-src 'self'; "
    "connect-src 'self'; img-src 'self' data:; form-action 'none'; base-uri 'none'; frame-ancestors 'none'",
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
}


@dataclass
class Config:
    """The service's settings, from `SPORK_*` environment variables."""

    agent_id: str
    environment_id: str
    database: str = "support.sqlite3"
    checker: str = "spork-config-check"
    repository: str = "https://github.com/hanshuebner/scsi-spork"
    # The request header with the forum account, set by the web server in
    # front of the service.
    user_header: str = "oidc_claim_sub"
    # The account of requests without that header, to try the service
    # without a login.
    dev_user: str = ""
    # What one conversation may cost at list prices, in US cents.
    budget_cents: int = 300
    # New conversations in 24 hours, in all and of one account.
    daily_chats: int = 30
    daily_chats_per_user: int = 4
    # Age at which conversations are deleted, at Anthropic and here.
    retention_days: int = 90

    @classmethod
    def from_environment(cls) -> "Config":
        values = {}
        for name, f in cls.__dataclass_fields__.items():
            value = os.environ.get(f"SPORK_{name.upper()}")
            if value:
                values[name] = int(value) if f.type is int else value
        missing = {"agent_id", "environment_id"} - values.keys()
        if missing:
            names = ", ".join(sorted(f"SPORK_{m.upper()}" for m in missing))
            raise SystemExit(f"not set: {names} (see support-bot/README.md)")
        return cls(**values)


class Store:
    """Which forum account has which conversation. The conversation itself
    is in the session. A row without a session is a conversation its user
    deleted; it counts for the daily limits until the day is over."""

    def __init__(self, path: str):
        self.db = sqlite3.connect(path, isolation_level=None)
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS chats (id TEXT PRIMARY KEY, user TEXT NOT NULL, "
            "session TEXT, title TEXT NOT NULL, created REAL NOT NULL)"
        )

    def today(self, user: str | None = None) -> int:
        """Conversations opened in the last 24 hours, of all or of `user`."""
        (n,) = self.db.execute(
            "SELECT count(*) FROM chats WHERE created > ? AND user = coalesce(?, user)",
            (time.time() - DAY, user),
        ).fetchone()
        return n

    def add(self, user: str, title: str) -> str:
        chat = secrets.token_urlsafe(12)
        self.db.execute("INSERT INTO chats VALUES (?, ?, NULL, ?, ?)", (chat, user, title, time.time()))
        return chat

    def bind(self, chat: str, session: str) -> None:
        self.db.execute("UPDATE chats SET session = ? WHERE id = ?", (session, chat))

    def session(self, chat: str, user: str) -> str | None:
        row = self.db.execute("SELECT session FROM chats WHERE id = ? AND user = ?", (chat, user)).fetchone()
        return row and row[0]

    def of_user(self, user: str) -> list[dict]:
        rows = self.db.execute(
            "SELECT id, title, created FROM chats WHERE user = ? AND session NOT NULL ORDER BY created DESC",
            (user,),
        )
        return [{"id": i, "title": t, "created": c} for i, t, c in rows]

    def past(self, seconds: float) -> list[tuple[str, str]]:
        """Conversations older than `seconds`, with their sessions."""
        return self.db.execute(
            "SELECT id, session FROM chats WHERE session NOT NULL AND created < ?", (time.time() - seconds,)
        ).fetchall()

    def clear(self, chat: str) -> None:
        self.db.execute("UPDATE chats SET session = NULL, title = '' WHERE id = ?", (chat,))

    def forget(self, chat: str) -> None:
        self.db.execute("DELETE FROM chats WHERE id = ?", (chat,))

    def forget_cleared(self) -> None:
        self.db.execute("DELETE FROM chats WHERE session IS NULL AND created < ?", (time.time() - DAY,))


@dataclass
class Service:
    config: Config
    client: AsyncAnthropic
    store: Store
    chats: dict[str, Conversation] = field(default_factory=dict)

    def user(self, request: Request) -> str:
        """The forum account of a request."""
        user = request.headers.get(self.config.user_header) or self.config.dev_user
        if not user:
            raise UserError(401, "login")
        return user

    async def check_config(self, given: object) -> str:
        """The tool `check_config` of the agent."""
        if not isinstance(given, dict) or given.get("format") not in ("toml", "ini"):
            raise ValueError("format must be toml or ini")
        text = given.get("text")
        if not isinstance(text, str) or len(text) > MAX_FILE:
            raise ValueError("text must be the text of the file")
        pipe = asyncio.subprocess.PIPE
        process = await asyncio.create_subprocess_exec(
            self.config.checker, given["format"], stdin=pipe, stdout=pipe, stderr=pipe
        )
        try:
            out, err = await asyncio.wait_for(process.communicate(text.encode()), 10)
        except TimeoutError:
            process.kill()
            await process.wait()
            raise ValueError("the check took too long") from None
        if process.returncode not in (0, 1):
            raise ValueError(err.decode(errors="replace").strip() or "the check did not run")
        return out.decode(errors="replace")

    async def open(self, user: str, report: Report) -> str:
        """Starts a session for `report`; returns the conversation's ID."""
        if self.store.today(user) >= self.config.daily_chats_per_user:
            raise UserError(429, "user_limit")
        if self.store.today() >= self.config.daily_chats:
            raise UserError(429, "daily_limit")
        chat = self.store.add(user, report.title)
        try:
            resources = [
                {
                    "type": "github_repository",
                    "url": self.config.repository,
                    "mount_path": "/workspace/scsi-spork",
                }
            ]
            for name, text in report.files.items():
                # The session keeps a copy of its own.
                file = await self.client.beta.files.upload(
                    file=(name, text.encode(), "text/plain"), expires_in_seconds=3600
                )
                path = f"{FOLDER.removeprefix('/mnt/session/uploads')}/{name}"
                resources.append({"type": "file", "file_id": file.id, "mount_path": path})
            session = await self.client.beta.sessions.create(
                agent=self.config.agent_id,
                environment_id=self.config.environment_id,
                title="Support conversation",
                resources=resources,
                async_tools={"type": "enabled"},
                budget={
                    "type": "limit",
                    "max_list_cost": {"amount": str(self.config.budget_cents), "currency": "USD"},
                },
                initial_events=[{"type": "user.message", "content": report.message()}],
            )
        except BaseException:
            self.store.forget(chat)
            raise
        self.store.bind(chat, session.id)
        log.info("new session %s", session.id)
        return chat

    def chat(self, request: Request) -> Conversation:
        """The conversation a request names, when it is of its account."""
        session = self.store.session(request.path_params["chat"], self.user(request))
        if not session:
            raise UserError(404, "no_chat")
        for key in [k for k, c in self.chats.items() if c.unused and k != session]:
            del self.chats[key]
        if session not in self.chats:
            self.chats[session] = Conversation(self.client, session, self.check_config)
        return self.chats[session]

    async def delete(self, chat: str, session: str) -> None:
        """Deletes a conversation at Anthropic and here."""
        conversation = self.chats.pop(session, None)
        if conversation:
            await conversation.end()
        sessions = self.client.beta.sessions
        try:
            if (await sessions.retrieve(session)).status in ("running", "rescheduling"):
                await sessions.events.send(session, events=[{"type": "user.interrupt"}])
                for _ in range(40):
                    await asyncio.sleep(0.5)
                    if (await sessions.retrieve(session)).status in ("idle", "terminated"):
                        break
            await sessions.delete(session)
        except NotFoundError:
            pass
        self.store.clear(chat)
        log.info("deleted session %s", session)

    async def delete_old(self) -> None:
        """Deletes the conversations past the retention time, every hour."""
        while True:
            for chat, session in self.store.past(self.config.retention_days * DAY):
                try:
                    await self.delete(chat, session)
                except APIError as error:
                    log.warning("deleting session %s: %s", session, error)
            self.store.forget_cleared()
            await asyncio.sleep(3600)


async def body(request: Request) -> dict:
    # A form on another site cannot send this type without being asked.
    if request.headers.get("content-type", "").partition(";")[0] != "application/json":
        raise UserError(415, "unreadable")
    data = bytearray()
    async for chunk in request.stream():
        data += chunk
        if len(data) > MAX_BODY:
            raise UserError(413, "too_large")
    try:
        value = json.loads(data)
    except ValueError:
        value = None
    if not isinstance(value, dict):
        raise UserError(400, "unreadable")
    return value


async def list_chats(request: Request) -> JSONResponse:
    service: Service = request.app.state.service
    return JSONResponse({"chats": service.store.of_user(service.user(request))})


async def new_chat(request: Request) -> JSONResponse:
    service: Service = request.app.state.service
    user = service.user(request)
    report = Report.from_form(await body(request))
    return JSONResponse({"chat": await service.open(user, report)}, 201)


async def delete_chat(request: Request) -> JSONResponse:
    service: Service = request.app.state.service
    session = service.chat(request).session_id
    await service.delete(request.path_params["chat"], session)
    return JSONResponse({})


async def new_message(request: Request) -> JSONResponse:
    chat = request.app.state.service.chat(request)
    data = await body(request)
    text = text_field(data, "text", True, MAX_MESSAGE)
    content = [{"type": "text", "text": text}]
    attached = text_field(data, "file", False, MAX_FILE)
    if attached:
        name = text_field(data, "name", False, 200) or "file"
        content[0]["text"] += f"\n\n[{name}]"
        content.append({"type": "text", "text": f"Attached file {name}:\n\n{attached}"})
    await chat.say(content)
    return JSONResponse({}, 202)


async def events(request: Request) -> StreamingResponse:
    chat = request.app.state.service.chat(request)

    async def lines():
        async with contextlib.aclosing(chat.watch()) as messages:
            async for message in messages:
                yield json.dumps(message or {"type": "alive"}) + "\n"

    return StreamingResponse(
        lines(),
        media_type="application/x-ndjson",
        headers={"Cache-Control": "no-store", "X-Accel-Buffering": "no"},
    )


def page(name: str):
    """Serves pages/<language>/<name>. `?lang=` chooses the language and keeps
    the choice in a cookie; the page links to itself in the other language."""

    async def serve(request: Request) -> HTMLResponse:
        lang = language(request)
        other = next(code for code in LANGUAGES if code != lang)
        query = {k: v for k, v in request.query_params.items() if k != COOKIE} | {COOKIE: other}
        values = {
            "retention_days": str(request.app.state.service.config.retention_days),
            "other_language": escape(f"{request.url.path}?{urlencode(query)}"),
        }
        text = (PAGES / lang / name).read_text()
        for key, value in values.items():
            text = text.replace("{{" + key + "}}", value)
        response = HTMLResponse(text, headers={"Cache-Control": "no-cache", "Vary": "Accept-Language, Cookie"})
        if request.query_params.get(COOKIE) in LANGUAGES:
            response.set_cookie(COOKIE, lang, max_age=365 * 86400, samesite="lax")
        return response

    return serve


def refuse(status: int, text: str) -> JSONResponse:
    return JSONResponse({"error": text}, status)


def refused(request: Request, error: UserError) -> JSONResponse:
    return refuse(error.status, error.text(language(request)))


async def api_failed(request: Request, error: Exception) -> JSONResponse:
    log.error("Claude API: %s", error)
    if getattr(error, "status_code", None) == 400:
        return refused(request, UserError(409, "cannot_go_on"))
    return refused(request, UserError(502, "unreachable"))


class SecurityHeaders:
    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        async def with_headers(message):
            if message["type"] == "http.response.start":
                message["headers"] = [
                    *message.get("headers", []),
                    *((k.lower().encode(), v.encode()) for k, v in HEADERS.items()),
                ]
            await send(message)

        await self.app(scope, receive, with_headers if scope["type"] == "http" else send)


def create_app(config: Config, client: AsyncAnthropic | None = None) -> Starlette:
    @contextlib.asynccontextmanager
    async def lifespan(app):
        service = Service(config, client or AsyncAnthropic(), Store(config.database))
        app.state.service = service
        cleaner = asyncio.create_task(service.delete_old())
        yield
        cleaner.cancel()
        await asyncio.gather(*(c.close() for c in service.chats.values()))

    app = Starlette(
        lifespan=lifespan,
        routes=[
            # Open to everyone.
            Route("/", page("index.html")),
            Route("/privacy", page("privacy.html")),
            # Behind the forum login.
            Route("/help", page("help.html")),
            Route("/api/chats", list_chats),
            Route("/api/chats", new_chat, methods=["POST"]),
            Route("/api/chats/{chat}", delete_chat, methods=["DELETE"]),
            Route("/api/chats/{chat}/messages", new_message, methods=["POST"]),
            Route("/api/chats/{chat}/events", events),
            Mount("/static", StaticFiles(directory=STATIC)),
        ],
        exception_handlers={
            UserError: refused,
            HTTPException: lambda _, e: refuse(e.status_code, e.detail),
            APIError: api_failed,
        },
    )
    app.add_middleware(SecurityHeaders)
    return app


def main() -> None:
    import uvicorn

    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(name)s: %(message)s")
    logging.getLogger("httpx2").setLevel(logging.WARNING)
    uvicorn.run(
        create_app(Config.from_environment()),
        host=os.environ.get("SPORK_LISTEN", "127.0.0.1"),
        port=int(os.environ.get("SPORK_PORT", "8733")),
        access_log=False,
        # Open event streams end with the service.
        timeout_graceful_shutdown=3,
    )


if __name__ == "__main__":
    main()
