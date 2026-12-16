"""The problem report: validation of the form, removal of passwords, and the
message that opens the conversation."""

import re
from dataclasses import dataclass

# Name, label, required, most characters.
FIELDS = [
    ("board", "Board", True, 200),
    ("module", "Pico module", True, 200),
    ("firmware", "Firmware version", True, 100),
    ("host", "Host computer, operating system, SCSI adapter", True, 2000),
    ("bus", "Other devices on the bus, cabling, termination", False, 2000),
    ("problem", "Problem", True, 20_000),
]
# Form field, name of the file the assistant gets, label.
FILES = [
    ("log", "log.txt", "Log"),
    ("lastlog", "lastlog.txt", "Log of the run before"),
    ("config", "config.txt", "Card configuration"),
    ("settings", "settings.txt", "Board settings"),
]
# The agreements the form asks for, and what is missing without them.
CONSENTS = [
    ("consent_anthropic", "Please agree that Anthropic analyses your report. Without that the assistant cannot help."),
    ("consent_checked", "Please confirm that you have checked the report for personal details."),
]
MAX_FILE = 1_000_000
MAX_MESSAGE = 20_000
FOLDER = "/mnt/session/uploads/report"

_PASSWORD = re.compile(
    r"""(?isx)
    ( (?:password|passphrase|psk) ["']? [ \t]* [=:] [ \t]* )
    (?: \"{3}.*?(?:\"{3}|\Z) | '{3}.*?(?:'{3}|\Z)
      | "(?:\\.|[^"\\\n])*" | '[^'\n]*'
      | [^\s"'][^\n]* )
    """
)


class InvalidReport(ValueError):
    """The form is incomplete or too large; the text is for the user."""


def without_passwords(text: str) -> str:
    return _PASSWORD.sub(r"\1[removed]", text)


def text_field(data: dict, name: str, label: str, required: bool, most: int) -> str:
    value = data.get(name, "")
    if not isinstance(value, str):
        raise InvalidReport(f"{label}: not a text.")
    value = value.replace("\r\n", "\n").replace("\0", "").strip()
    if required and not value:
        raise InvalidReport(f"{label}: please fill this in.")
    if len(value) > most:
        raise InvalidReport(f"{label}: at most {most} characters, this has {len(value)}.")
    return without_passwords(value)


@dataclass
class Report:
    fields: dict[str, str]
    files: dict[str, str]

    @classmethod
    def from_form(cls, data: object) -> "Report":
        if not isinstance(data, dict):
            raise InvalidReport("The form could not be read.")
        for name, missing in CONSENTS:
            if data.get(name) is not True:
                raise InvalidReport(missing)
        texts = {file: text_field(data, name, label, False, MAX_FILE) for name, file, label in FILES}
        return cls(
            {name: text_field(data, name, *rest) for name, *rest in FIELDS},
            {file: text for file, text in texts.items() if text},
        )

    @property
    def title(self) -> str:
        """The first line of the problem, for the list of conversations."""
        line = self.fields["problem"].splitlines()[0]
        return line if len(line) <= 80 else line[:79] + "…"

    def message(self) -> list[dict]:
        """The first message: what the user wrote, then where the files are."""
        shown = "\n\n".join(
            f"**{label}:** {self.fields[name]}" for name, label, *_ in FIELDS if self.fields[name]
        )
        notes = [
            f"{file}: {FOLDER}/{file}" if file in self.files else f"{file}: not supplied"
            for _, file, _ in FILES
        ]
        return [
            {"type": "text", "text": shown},
            {"type": "text", "text": "Files of the report:\n" + "\n".join(notes)},
        ]
