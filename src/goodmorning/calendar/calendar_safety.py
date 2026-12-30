"""Credential-redacted calendar text; source invitations remain authoritative."""

import re
from urllib.parse import parse_qsl, urlsplit

SECRET_KEYS = {
    "passcode",
    "password",
    "pwd",
    "token",
    "access_token",
    "auth",
    "authorization",
    "key",
    "api_key",
    "sig",
    "signature",
    "client_secret",
    "jwt",
    "mtid",
}


_TRAILING_URL_PUNCT = ".,;:!?)\"'’”」』）》]"


def safe_text(text):
    def link(match):
        raw = match[0]
        value = raw.rstrip(_TRAILING_URL_PUNCT)
        trailing = raw[len(value) :]
        if not value:
            return raw
        try:
            parsed = urlsplit(value)
            host = (parsed.hostname or "").casefold()
            path = parsed.path.casefold()
            joining = (
                (
                    host == "teams.microsoft.com"
                    and path.startswith(("/meet/", "/l/meetup-join/"))
                )
                or (
                    (host == "zoom.us" or host.endswith(".zoom.us"))
                    and path.startswith(("/j/", "/s/"))
                )
                or (
                    host == "meet.google.com"
                    and re.fullmatch(
                        r"/[a-z]{3}-[a-z]{4}-[a-z]{3}", path, re.IGNORECASE
                    )
                )
            )
            sensitive = (
                parsed.username is not None
                or parsed.password is not None
                or (
                    {key.casefold() for key, _ in parse_qsl(parsed.query)} & SECRET_KEYS
                )
                or joining
            )
        except ValueError:
            sensitive = True
        return (
            ("[protected link omitted; use original invitation]" + trailing)
            if sensitive
            else raw
        )

    text = re.sub(r"https?://[^\s<>]+", link, text, flags=re.IGNORECASE)
    return re.sub(
        r"(?i)(\b(?:passcode|password|pin|token|authorization|access[_ -]?token|api[_ -]?key)\s*[:=][ \t]*)"
        r"(\[(?:protected link )?omitted; use original invitation\]|\"[^\"]*\"|'[^']*'|[^\s<]+)",
        r"\1[omitted; use original invitation]",
        text,
    )


def safe_value(value):
    if isinstance(value, str):
        return safe_text(value)
    if isinstance(value, dict):
        return {key: safe_value(item) for key, item in value.items()}
    if isinstance(value, list):
        return [safe_value(item) for item in value]
    return value


# Meeting-invitation boilerplate never belongs in briefing preparation.
# Preparation is concise attendee requirements (slides, questions, materials).
# Join instructions, help links, organiser controls and privacy footers stay
# in the original invitation; the schedule only references that invitation.
_BOILERPLATE_URL_PARTS = (
    "aka.ms/jointeamsmeeting",
    "teams.microsoft.com/meetingoptions",
    "teams.microsoft.com/l/meetup-join",
    "teams.microsoft.com/meet/",
    "dialin.teams.cloud.microsoft",
    "dialin.teams.microsoft.com",
)

_BOILERPLATE_URL_RE = re.compile(r"https?://[^\s<>\]]+", re.IGNORECASE)


def _is_boilerplate_url(url: str) -> bool:
    lowered = url.casefold()
    return any(part in lowered for part in _BOILERPLATE_URL_PARTS)


def clean_preparation(text: str | None) -> str:
    """Return concise preparation requirements without meeting boilerplate.

    Removes Teams join/help/organiser/privacy footers, redacted credential
    placeholders, meeting IDs and separator runs. Keeps legitimate
    preparation text and unrelated public links. Idempotent.
    """
    if not text or not isinstance(text, str):
        return ""
    cleaned = safe_text(text)
    # Remove full boilerplate constructs that pair a label with a URL.
    cleaned = re.sub(r"(?i)need help\?\s*https?://[^\s<>\]]+", " ", cleaned)
    cleaned = re.sub(
        r"(?i)for organisers?:\s*meeting options\s*<?https?://[^\s<>\]]+>?",
        " ",
        cleaned,
    )
    cleaned = re.sub(
        r"(?i)meeting options\s*<?https?://teams\.microsoft\.com/meetingoptions[^\s<>\]]*>?",
        " ",
        cleaned,
    )
    cleaned = re.sub(
        r"(?i)privacy and security\s*<?https?://[^\s<>\]]+>?", " ", cleaned
    )
    cleaned = re.sub(r"(?i)\[company logo\]\s*", " ", cleaned)
    cleaned = re.sub(r"(?i)system reference:\s*<?\[.*?omitted.*?\]>?", " ", cleaned)

    # Strip bare boilerplate URLs, keeping unrelated public links.
    def _strip_boilerplate(match):
        raw = match[0]
        url = raw.rstrip(_TRAILING_URL_PUNCT)
        return (" " + raw[len(url) :]) if _is_boilerplate_url(url) else raw

    cleaned = _BOILERPLATE_URL_RE.sub(_strip_boilerplate, cleaned)
    # Remove redacted credential placeholders and their dangling labels.
    cleaned = re.sub(
        r"\[protected link omitted; use original invitation\]", " ", cleaned
    )
    cleaned = re.sub(r"\[omitted; use original invitation\]", " ", cleaned)
    cleaned = re.sub(r"(?i)microsoft teams meeting\s*join:\s*", " ", cleaned)
    cleaned = re.sub(r"(?i)\bdial\s+in\s+by\s+phone\b[^\n]*", " ", cleaned)
    cleaned = re.sub(
        r"(?i)\bfind\s+a\s+local\s+number\s*<?https?://[^\s<>\]]*>?", " ", cleaned
    )
    cleaned = re.sub(r"(?i)\bphone\s+conference\s+id\s*:?\s*[\d\s\-#*]*", " ", cleaned)
    cleaned = re.sub(
        r"(?i)\breset\s+(?:dial-in\s+)?pin\s*<?https?://[^\s<>\]]*>?", " ", cleaned
    )
    cleaned = re.sub(r"(?i)\btel:\+?[0-9\-\(\)\s,#*]+", " ", cleaned)
    cleaned = re.sub(r"(?i)\bmeeting\s*id\s*:?\s*[\d\s\-]*", " ", cleaned)
    cleaned = re.sub(r"(?i)\b(passcode|password|pin)\s*:\s*", " ", cleaned)
    # Drop stray angle brackets left by <url> wrapping.
    cleaned = re.sub(r"[<>]+", " ", cleaned)
    # Split into lines and keep only lines with real preparation content.
    kept: list[str] = []
    for raw_line in cleaned.splitlines():
        line = re.sub(r"\s+", " ", raw_line).strip(" _-|·•\t")
        if not line:
            continue
        lowered = line.casefold()
        if not any(ch.isalnum() for ch in lowered):
            continue
        if lowered in ("microsoft teams meeting", "microsoft teams"):
            continue
        if "meeting options" in lowered:
            continue
        if "for organis" in lowered:
            continue
        if "system reference" in lowered:
            continue
        if "company logo" in lowered:
            continue
        if "privacy and security" in lowered:
            continue
        if any(
            marker in lowered
            for marker in (
                "dial in by phone",
                "find a local number",
                "phone conference id",
                "reset dial-in pin",
                "pstnconferencing",
            )
        ):
            continue
        if re.search(r",,[\d\s]+#", line):
            continue
        if lowered in ("need help?", "need help"):
            continue
        if "microsoft teams" in lowered and (
            "join" in lowered
            or "http" in lowered
            or "omitted" in lowered
            or "meeting id" in lowered
        ):
            continue
        # A line that is only punctuation/labels after stripping is not preparation.
        if re.fullmatch(r"[\W_]+", line):
            continue
        # Drop generic email greetings ("Hi all,", "Hello team,", "Dear everyone,")
        if re.fullmatch(
            r"(?:hi|hello|hey|dear)\s+(?:all|everyone|everybody|team|folks|colleagues|dr\.?\s+\w+|[A-Z][a-z]+)[,!.:]?",
            line,
            re.IGNORECASE,
        ):
            continue
        # Drop email sign-off lines and any short trailing signature name right after them.
        if re.fullmatch(
            r"(?:best|kind\s+regards|best\s+regards|warm\s+regards|regards|thanks|thank\s+you|cheers|sincerely|yours)[,!.:]?(?:\s+[A-Z][a-z]+(?:\s+[A-Z][a-z]+)?)?",
            line,
            re.IGNORECASE,
        ):
            break
        kept.append(line.strip(" -|"))
    result = "\n".join(kept)
    result = re.sub(
        r"(?i)^(?:hi|hello|hey|dear)\s+(?:all|everyone|everybody|team|folks|colleagues)[,!.:]\s*",
        "",
        result,
    )
    result = re.sub(r"\n{3,}", "\n\n", result).strip()
    result = re.sub(r"[ \t]{2,}", " ", result)
    if result and not any(ch.isalnum() for ch in result):
        return ""
    return result
