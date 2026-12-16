"""One support conversation: follows a Managed Agents session, answers its
tool calls, and hands what the user should see to the browsers watching it.

The state is rebuilt from the session's own events on every connection, so a
dropped stream or a restart of this service loses nothing."""

import asyncio
import logging
from collections.abc import AsyncIterator, Awaitable, Callable

from anthropic import APIError, AsyncAnthropic

log = logging.getLogger(__name__)

Check = Callable[[object], Awaitable[str]]

# What the page shows while a built-in tool runs.
ACTIVITIES = {
    "bash": "Looking through the project",
    "grep": "Searching the manual and the source",
    "glob": "Searching the manual and the source",
    "read": "Reading",
    "check_config": "Checking a configuration",
}
# How a stop reason shows on the page; any other one is a finished turn.
STOPS = {"budget_reached": "limit", "retries_exhausted": "error", "refusal": "refused"}


def retryable(error: APIError) -> bool:
    status = getattr(error, "status_code", None) or 500
    # An error event inside a stream has status 200.
    return not 400 <= status < 500 or status in (408, 409, 429)


class Conversation:
    def __init__(self, client: AsyncAnthropic, session_id: str, check: Check, pause: float = 1):
        self.sessions = client.beta.sessions
        self.session_id = session_id
        self.check = check
        self.pause = pause
        self.status = "working"
        self.items: dict[str, dict] = {}
        self._watchers: set[asyncio.Queue] = set()
        self._driver: asyncio.Task | None = None
        self._wanted = 0
        self._loaded = False
        self._reset()

    def _reset(self) -> None:
        self._seen: set[str] = set()
        self._queued: set[str] = set()
        self._calls: dict[str, object] = {}
        self._states: dict[str, str] = {}
        self._done = False

    # For the web service

    @property
    def unused(self) -> bool:
        return not self._watchers and (self._driver is None or self._driver.done())

    async def say(self, content: list[dict]) -> None:
        """Sends a user message."""
        await self.sessions.events.send(
            self.session_id, events=[{"type": "user.message", "content": content}]
        )
        self._wanted += 1
        self._set_status("working")
        self._drive()

    async def watch(self) -> AsyncIterator[dict | None]:
        """The conversation so far, then what happens; `None` now and then
        when nothing does. Ends when the reader falls far behind."""
        queue: asyncio.Queue = asyncio.Queue(1000)
        for item in self.items.values():
            queue.put_nowait(item)
        queue.put_nowait({"type": "status", "status": self.status})
        self._watchers.add(queue)
        if not self._loaded:
            self._drive()
        try:
            while queue in self._watchers or not queue.empty():
                try:
                    yield await asyncio.wait_for(queue.get(), 20)
                except TimeoutError:
                    yield None
        finally:
            self._watchers.discard(queue)

    async def close(self) -> None:
        if self._driver:
            self._driver.cancel()
            await asyncio.gather(self._driver, return_exceptions=True)

    async def end(self) -> None:
        """Stops following, and tells the pages that the conversation is over."""
        await self.close()
        self._loaded = True
        self._set_status("ended")

    # Towards the browsers

    def _publish(self, message: dict) -> None:
        for queue in list(self._watchers):
            try:
                queue.put_nowait(message)
            except asyncio.QueueFull:
                self._watchers.discard(queue)

    def _set_status(self, status: str) -> None:
        if status != self.status:
            self.status = status
            self._publish({"type": "status", "status": status})

    def _show(self, event_id: str, role: str, text: str) -> None:
        item = {"type": "item", "id": event_id, "role": role, "text": text}
        if text and self.items.get(event_id) != item:
            self.items[event_id] = item
            self._publish(item)

    # Towards the session

    def _drive(self) -> None:
        if self._driver is None or self._driver.done():
            self._driver = asyncio.create_task(self._run())

    async def _run(self) -> None:
        try:
            async with asyncio.TaskGroup() as group:
                tasks: dict[str, asyncio.Task] = {}
                await self._follow(group, tasks)
                for task in tasks.values():
                    task.cancel()
        except* APIError as errors:
            log.error("session %s: %s", self.session_id, errors.exceptions[0])
            self._failed()
        except* Exception:
            log.exception("session %s", self.session_id)
            self._failed()

    def _failed(self) -> None:
        # The next page that watches tries again.
        self._loaded = False
        self._set_status("error")

    async def _follow(self, group: asyncio.TaskGroup, tasks: dict[str, asyncio.Task]) -> None:
        """Reads events until the turn is over and no message came meanwhile."""
        while True:
            wanted = self._wanted
            try:
                # The stream opens before the history is read, so that no
                # event falls between them.
                async with await self.sessions.events.stream(
                    self.session_id, event_deltas=["agent.message"]
                ) as stream:
                    self._reset()
                    async for event in self.sessions.events.list(self.session_id):
                        self._track(event)
                    self._loaded = True
                    self._answer(group, tasks)
                    if not self._done:
                        async for event in stream:
                            self._track(event)
                            self._answer(group, tasks)
                            if self._done:
                                break
                if self._done and wanted == self._wanted:
                    return
            except APIError as error:
                if not retryable(error):
                    raise
                log.warning("session %s: reconnecting: %s", self.session_id, error)
            await asyncio.sleep(self.pause)

    def _track(self, event) -> None:
        if event.type == "event_delta":
            text = getattr(event.delta.content, "text", "")
            self._publish({"type": "delta", "id": event.event_id, "text": text})
            return
        event_id = getattr(event, "id", None)
        if not event_id or event_id in self._seen:
            return
        if event.processed_at:
            self._seen.add(event_id)
        match event.type:
            case "user.message":
                # The first block is what the user wrote.
                self._show(event_id, "user", getattr(event.content[0], "text", ""))
                if event.processed_at:
                    self._queued.discard(event_id)
                else:
                    self._queued.add(event_id)
                self._begin()
            case "agent.message":
                text = "".join(b.text for b in event.content if b.type == "text")
                self._show(event_id, "assistant", text)
            case "agent.tool_use" | "agent.custom_tool_use":
                self._calls[event_id] = event
                self._publish({"type": "activity", "text": ACTIVITIES.get(event.name, "Working")})
            case "agent.tool_result":
                self._states[event.tool_use_id] = "closed"
            case "user.custom_tool_result":
                self._states[event.custom_tool_use_id] = "closed"
            case "user.tool_confirmation" if event.processed_at:
                self._states.setdefault(event.tool_use_id, event.result)
            case "session.error":
                log.warning("session %s: %s", self.session_id, event.error)
            case "session.status_running":
                self._begin()
            case "session.status_idle":
                self._idle(event)
            case "session.status_terminated" | "session.deleted":
                self._end("ended")

    def _begin(self) -> None:
        self._done = False
        self._set_status("working")

    def _end(self, status: str) -> None:
        self._done = True
        self._calls.clear()
        self._set_status(status)

    def _idle(self, event) -> None:
        reason = event.stop_reason.type
        if event.stop_details and event.stop_details.type == "refusal":
            reason = "refusal"
        if reason == "requires_action":
            return
        # A message still in the queue starts the next turn by itself.
        if reason == "end_turn" and self._queued:
            return
        self._end(STOPS.get(reason, "idle"))

    def _answer(self, group: asyncio.TaskGroup, tasks: dict[str, asyncio.Task]) -> None:
        """Starts the answer of every call that waits for one, once."""
        for call in self._calls.values():
            state = self._states.get(call.id, call.evaluated_permission)
            if state == "ask":
                # Nobody is there to approve a call.
                step, key = self._deny(call), f"deny {call.id}"
            elif state == "allow" and call.type == "agent.custom_tool_use":
                step, key = self._run_tool(call), f"run {call.id}"
            else:
                continue
            if key in tasks:
                step.close()
            else:
                tasks[key] = group.create_task(step)

    async def _deny(self, call) -> None:
        await self._send(
            {
                "type": "user.tool_confirmation",
                "tool_use_id": call.id,
                "result": "deny",
                "deny_message": "Not available in a support conversation. Work without it.",
            }
        )

    async def _run_tool(self, call) -> None:
        failed = False
        try:
            if call.name != "check_config":
                raise ValueError(f"unknown tool {call.name}")
            text = await self.check(call.input)
        except Exception as error:
            log.warning("session %s: %s failed: %s", self.session_id, call.name, error)
            text, failed = f"The tool failed: {error}", True
        await self._send(
            {
                "type": "user.custom_tool_result",
                "custom_tool_use_id": call.id,
                "content": [{"type": "text", "text": text}],
                "is_error": failed,
            }
        )

    async def _send(self, event: dict) -> None:
        while True:
            try:
                await self.sessions.events.send(self.session_id, events=[event])
                return
            except APIError as error:
                status = getattr(error, "status_code", None)
                if status in (401, 403):
                    raise
                if not retryable(error):
                    # The call was closed meanwhile, or the session is gone.
                    log.warning("session %s: answer refused: %s", self.session_id, error)
                    return
                await asyncio.sleep(5 * self.pause)
