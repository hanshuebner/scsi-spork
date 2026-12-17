"""The languages of the pages and of the messages the service shows users.

Each page is in one language: the one the visitor chose (cookie `lang`, set
by the link `?lang=` on every page), or else the first of the browser's
languages that the service has, or else English."""

from starlette.requests import Request

LANGUAGES = ("en", "de")
COOKIE = "lang"

MESSAGES = {
    "login": {
        "en": "Please log in.",
        "de": "Bitte melde dich an.",
    },
    "unreadable": {
        "en": "The request could not be read.",
        "de": "Die Anfrage konnte nicht gelesen werden.",
    },
    "too_large": {
        "en": "The files are too large.",
        "de": "Die Dateien sind zu groß.",
    },
    "user_limit": {
        "en": "You have opened several conversations today. Please go on in one of them.",
        "de": "Du hast heute schon mehrere Unterhaltungen begonnen. Bitte mach in einer davon weiter.",
    },
    "daily_limit": {
        "en": "The assistant has reached its limit for today. Please try again tomorrow.",
        "de": "Der Assistent hat seine Grenze für heute erreicht. Bitte versuch es morgen wieder.",
    },
    "no_chat": {
        "en": "This conversation does not exist, or belongs to another account.",
        "de": "Diese Unterhaltung gibt es nicht, oder sie gehört zu einem anderen Konto.",
    },
    "cannot_go_on": {
        "en": "The conversation cannot go on. Please start a new one.",
        "de": "Die Unterhaltung kann nicht weitergehen. Bitte beginne eine neue.",
    },
    "unreachable": {
        "en": "The assistant cannot be reached at the moment. Please try again later.",
        "de": "Der Assistent ist gerade nicht erreichbar. Bitte versuch es später wieder.",
    },
    "form_unreadable": {
        "en": "The form could not be read.",
        "de": "Das Formular konnte nicht gelesen werden.",
    },
    "consent_anthropic": {
        "en": "Please agree that Anthropic analyses your report. Without that the assistant cannot help.",
        "de": "Bitte willige ein, dass Anthropic deinen Bericht auswertet. Ohne das kann der Assistent nicht helfen.",
    },
    "consent_checked": {
        "en": "Please confirm that you have checked the report for personal details.",
        "de": "Bitte bestätige, dass du den Bericht auf persönliche Angaben geprüft hast.",
    },
    "not_text": {
        "en": "{label}: not a text.",
        "de": "{label}: kein Text.",
    },
    "required": {
        "en": "{label}: please fill this in.",
        "de": "{label}: bitte ausfüllen.",
    },
    "too_long": {
        "en": "{label}: at most {most} characters, this has {length}.",
        "de": "{label}: höchstens {most} Zeichen, hier sind es {length}.",
    },
}

# The form's fields, as the form names them.
LABELS = {
    "board": {"en": "Board", "de": "Board"},
    "module": {"en": "Pico module", "de": "Pico-Modul"},
    "firmware": {"en": "Firmware version", "de": "Firmware-Version"},
    "host": {"en": "Computer, operating system, SCSI adapter", "de": "Computer, Betriebssystem, SCSI-Adapter"},
    "bus": {"en": "Other devices on the bus, cable, termination", "de": "Weitere Geräte am Bus, Kabel, Terminierung"},
    "problem": {"en": "Problem", "de": "Problem"},
    "log": {"en": "Log", "de": "Log"},
    "lastlog": {"en": "Log of the run before", "de": "Log des Laufs davor"},
    "config": {"en": "Card configuration", "de": "Kartenkonfiguration"},
    "settings": {"en": "Board settings", "de": "Board-Einstellungen"},
    "text": {"en": "Message", "de": "Nachricht"},
    "file": {"en": "File", "de": "Datei"},
    "name": {"en": "File name", "de": "Dateiname"},
}


class UserError(Exception):
    """A refusal whose text is for the user, in the language of the request."""

    def __init__(self, status: int, key: str, field: str | None = None, **values: object):
        super().__init__(key)
        self.status, self.key, self.field, self.values = status, key, field, values

    def text(self, language: str) -> str:
        label = LABELS[self.field][language] if self.field else ""
        return MESSAGES[self.key][language].format(label=label, **self.values)


def _accepted(header: str) -> list[str]:
    """The primary language tags of an Accept-Language header, most wanted first."""
    ranked = []
    for position, part in enumerate(header.split(",")):
        tag, _, params = part.strip().partition(";")
        weight = 1.0
        for param in params.split(";"):
            name, _, value = param.strip().partition("=")
            if name == "q":
                try:
                    weight = float(value)
                except ValueError:
                    weight = 0.0
        if tag and weight > 0:
            ranked.append((-weight, position, tag.split("-")[0].lower()))
    return [tag for *_, tag in sorted(ranked)]


def language(request: Request) -> str:
    """The language of the page or message for `request`."""
    for chosen in (request.query_params.get(COOKIE), request.cookies.get(COOKIE)):
        if chosen in LANGUAGES:
            return chosen
    for tag in _accepted(request.headers.get("accept-language", "")):
        if tag in LANGUAGES:
            return tag
    return "en"
