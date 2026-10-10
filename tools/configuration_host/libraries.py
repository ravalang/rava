"""Bounded dependency readers for normalized TAPI and GNU linker scripts."""
from __future__ import annotations
from dataclasses import dataclass
from .bounds import CaptureError

MAX_INPUT = 1024 * 1024
MAX_TOKENS = 65_536
MAX_SCALAR = 4096
MAX_DOCUMENTS = 256
TOP_SCALARS = {"tbd-version", "install-name", "current-version", "compatibility-version", "swift-abi-version"}
TOP_LISTS = {"targets", "flags"}
SYMBOLS = {"symbols", "weak-symbols", "thread-local-symbols", "objc-classes", "objc-eh-types", "objc-ivars"}
ROWS = {
    "exports": SYMBOLS, "reexports": SYMBOLS, "undefineds": SYMBOLS,
    "reexported-libraries": {"libraries"}, "allowable-clients": {"clients"},
    "parent-umbrella": {"umbrella"},
}


@dataclass(frozen=True)
class TapiDependencies:
    provided: tuple[tuple[str, str], ...]
    reexported: tuple[tuple[str, str], ...]
    required: tuple[tuple[str, str], ...]


@dataclass(frozen=True)
class LinkInput:
    kind: str
    name: str
    as_needed: bool


def _text(raw):
    if not raw or len(raw) > MAX_INPUT:
        raise CaptureError("library dependency input exceeds its byte bound")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as error:
        raise CaptureError("library dependency input requires UTF-8") from error
    if any(ord(c) < 32 and c != "\n" for c in text):
        raise CaptureError("library dependency input has an unsupported control character")
    return text


class Tokens:
    def __init__(self):
        self.count = 0
    def scalar(self, value):
        self.count += 1
        if self.count > MAX_TOKENS:
            raise CaptureError("library dependency token limit exceeded")
        if not value or len(value) > MAX_SCALAR or len(value.encode()) > MAX_SCALAR:
            raise CaptureError("library dependency scalar exceeds its bound")
        return value


def _scalar(text, tokens):
    value = text.strip()
    if "\n" in value:
        raise CaptureError("normalized TAPI multiline scalar is unsupported")
    if value.startswith("'"):
        if not value.endswith("'") or len(value) < 2:
            raise CaptureError("normalized TAPI scalar has invalid quoting")
        body = value[1:-1]
        at = 0
        while at < len(body):
            if body[at] == "'":
                if at + 1 >= len(body) or body[at + 1] != "'":
                    raise CaptureError("normalized TAPI scalar has invalid quoting")
                at += 1
            at += 1
        value = body.replace("''", "'")
    elif any(c in value for c in "'\"[]{}#&*!|>\\") or ": " in value:
        raise CaptureError("normalized TAPI scalar uses an unsupported construct")
    return tokens.scalar(value)


def _flow(text, tokens):
    if not text.startswith("[") or not text.endswith("]"):
        raise CaptureError("normalized TAPI requires a closed flow list")
    start, at, quoted = 1, 1, False
    while at < len(text) - 1:
        c = text[at]
        if c == "'":
            if quoted and at + 1 < len(text) - 1 and text[at + 1] == "'":
                at += 2
                continue
            quoted = not quoted
        if c == "," and not quoted:
            yield _scalar(text[start:at], tokens)
            start = at + 1
        elif c in "[]" and not quoted:
            raise CaptureError("normalized TAPI flow list cannot be nested")
        at += 1
    if quoted:
        raise CaptureError("normalized TAPI flow list has invalid quoting")
    final = text[start:-1].strip()
    if final:
        yield _scalar(final, tokens)
    elif start != 1:
        raise CaptureError("normalized TAPI flow list has a trailing separator")


def _install(value):
    parts = value.split("/")
    if not value.startswith("/") or "\\" in value or any(p in ("", ".", "..") for p in parts[1:]):
        raise CaptureError("TAPI install names require normalized absolute paths")
    return value


def _targets(value, tokens):
    result = set()
    for target in _flow(value, tokens):
        if len(result) >= 64 or len(target) > 128 or target in result or any(c not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-" for c in target):
            raise CaptureError("normalized TAPI target names must be bounded and unique")
        result.add(target)
    if not result:
        raise CaptureError("normalized TAPI target row is empty")
    return result


def tapi_dependencies(raw, selected_targets, budget):
    """Read the selected tool's normalized v4 text and embedded library names."""
    if not raw or len(raw) > MAX_INPUT:
        raise CaptureError("library dependency input exceeds its byte bound")
    if not 1 <= len(selected_targets) <= 16 or any(len(t) > 128 or len(t.encode()) > 128 for t in selected_targets):
        raise CaptureError("TAPI selection requires bounded explicit target names")
    # Decoded text, split line headers, one joined flow list and one scalar
    # coexist. Count line headers before splitlines allocates them, including
    # malformed inputs with many one-character lines.
    scratch = 20 * len(raw) + 64 * (raw.count(b"\n") + 1) + 128 * 1024
    with budget.scratch(scratch):
        text = _text(raw)
        lines = text.splitlines()
        tokens = Tokens()
        provided, required = set(), set()
        temporary = 0
        def remember(values, value):
            nonlocal temporary
            length = sum(len(part.encode()) for part in value)
            budget.compare(length)
            if value not in values:
                charge = 384 + 6 * length
                budget.record(charge)
                temporary += charge
                values.add(value)
        documents = 0
        top, row = set(), set()
        section = None
        document_targets, row_targets = set(), set()
        selected = False
        has_document = ended = False
        def finish():
            if not {"tbd-version", "targets", "install-name"}.issubset(top):
                raise CaptureError("normalized TAPI document needs version, targets and install name")
            if section is not None and row == {"targets"}:
                raise CaptureError("normalized TAPI target row has no payload")
            if documents == 1 and not selected:
                raise CaptureError("normalized TAPI root contains no selected architecture")
        at = 0
        while at < len(lines):
            line = lines[at]
            at += 1
            if not line.strip():
                continue
            if line == "--- !tapi-tbd":
                if has_document:
                    finish()
                documents += 1
                if documents > MAX_DOCUMENTS or ended:
                    raise CaptureError("normalized TAPI document limit or ordering failed")
                top, row, section = set(), set(), None
                document_targets, row_targets = set(), set()
                selected = False
                has_document = True
                continue
            if line == "...":
                if not has_document or ended:
                    raise CaptureError("normalized TAPI end marker has no document")
                finish()
                ended = True
                continue
            if not has_document or ended:
                raise CaptureError("normalized TAPI requires tagged v4 documents")
            indent = len(line) - len(line.lstrip(" "))
            content = line[indent:]
            new_row = content.startswith("- ")
            if new_row:
                content = content[2:]
            key, separator, value = content.partition(":")
            if not separator or not key or any(c not in "abcdefghijklmnopqrstuvwxyz-" for c in key):
                raise CaptureError("normalized TAPI has an invalid field")
            tokens.scalar(key)
            value = value.strip()
            if value.startswith("["):
                # Continuation lines belong to this field and must remain indented.
                pieces = [value]
                while not pieces[-1].rstrip().endswith("]"):
                    if at == len(lines) or not lines[at].startswith(" "):
                        raise CaptureError("normalized TAPI flow list is unfinished")
                    pieces.append(lines[at].strip())
                    at += 1
                value = "\n".join(pieces)
            if indent == 0:
                if new_row or key in top or key not in TOP_SCALARS | TOP_LISTS | ROWS.keys():
                    raise CaptureError("normalized TAPI has an unknown or duplicate field")
                if section is not None and row == {"targets"}:
                    raise CaptureError("normalized TAPI target row has no payload")
                top.add(key)
                row, section = set(), None
                if key in ROWS:
                    if value or not {"targets", "install-name"}.issubset(top):
                        raise CaptureError("normalized TAPI target sections require prior document identity")
                    section = key
                elif key in TOP_LISTS:
                    if key == "targets":
                        if "install-name" in top:
                            raise CaptureError("normalized TAPI targets must precede the install name")
                        document_targets = _targets(value, tokens)
                        selected = any(item in selected_targets for item in document_targets)
                    else:
                        for _ in _flow(value, tokens):
                            pass
                else:
                    scalar = _scalar(value, tokens)
                    if key == "tbd-version" and scalar != "4":
                        raise CaptureError("normalized TAPI version must be 4")
                    if key == "install-name":
                        if "targets" not in top:
                            raise CaptureError("normalized TAPI install name requires prior targets")
                        _install(scalar)
                        for target in document_targets:
                            if target in selected_targets:
                                key = (target, scalar)
                                if key in provided:
                                    raise CaptureError("normalized TAPI repeats a selected install name")
                                remember(provided, key)
                continue
            if section is None or indent not in (2, 4) or new_row != (indent == 2):
                raise CaptureError("normalized TAPI target row has unsupported indentation")
            if new_row:
                if row == {"targets"} or key != "targets":
                    raise CaptureError("normalized TAPI rows require targets before their payload")
                row = set()
            if key in row or key not in ROWS[section] | {"targets"}:
                raise CaptureError("normalized TAPI target row has an unknown or duplicate field")
            row.add(key)
            if key == "targets":
                row_targets = _targets(value, tokens)
                if not row_targets.issubset(document_targets):
                    raise CaptureError("normalized TAPI row target is absent from its document")
            elif key == "umbrella":
                _scalar(value, tokens)
            else:
                for item in _flow(value, tokens):
                    if key == "libraries":
                        _install(item)
                        for target in row_targets:
                            if target in selected_targets:
                                remember(required, (target, item))
        if not has_document:
            raise CaptureError("normalized TAPI has no document")
        finish()
        if not provided:
            raise CaptureError("normalized TAPI contains no selected architecture")
        # Output tuples coexist with the temporary membership sets while copying.
        output_charge = 320 + 16 * (len(provided) + 2 * len(required))
        output_charge += sum(128 + 6 * sum(len(p.encode()) for p in v) for v in provided)
        output_charge += sum(128 + 6 * sum(len(p.encode()) for p in v) for v in required)
        budget.reserve(output_charge)
        result = TapiDependencies(tuple(sorted(provided)), tuple(sorted(required)),
                                  tuple(sorted(v for v in required if v not in provided)))
        del provided, required
        budget.release(temporary)
        return result


def _script_tokens(text, counter):
    at = 0
    while at < len(text):
        if text[at].isspace() or text[at] in ",;":
            at += 1
            continue
        if text.startswith("/*", at):
            end = text.find("*/", at + 2)
            if end < 0:
                raise CaptureError("GNU linker script has an unfinished comment")
            at = end + 2
            continue
        if text[at] == "#":
            end = text.find("\n", at + 1)
            at = len(text) if end < 0 else end + 1
            continue
        if text[at] in "()":
            yield counter.scalar(text[at])
            at += 1
            continue
        start = at
        if text[at] in "'\"":
            quote = text[at]
            at += 1
            start = at
            while at < len(text) and text[at] != quote:
                if text[at] in "\\\n":
                    raise CaptureError("GNU linker script quoted path uses an unsupported escape")
                at += 1
            if at == len(text):
                raise CaptureError("GNU linker script has an unfinished quote")
            yield counter.scalar(text[start:at])
            at += 1
        else:
            while at < len(text) and not text[at].isspace() and text[at] not in "(),;":
                at += 1
            yield counter.scalar(text[start:at])


def gnu_inputs(raw, budget):
    """Return ordered file/library operands from the reviewed GNU script subset."""
    if not raw or len(raw) > MAX_INPUT:
        raise CaptureError("library dependency input exceeds its byte bound")
    with budget.scratch(8 * len(raw) + 128 * 1024):
        tokens = iter(_script_tokens(_text(raw), Tokens()))
        stack, result = [], []
        pending = None
        format_seen = False
        for token in tokens:
            if pending is not None:
                if token != "(":
                    raise CaptureError("GNU linker directive requires an input list")
                stack.append(pending)
                pending = None
                if len(stack) > 64:
                    raise CaptureError("GNU linker script depth limit exceeded")
                continue
            if token in ("GROUP", "INPUT", "AS_NEEDED", "OUTPUT_FORMAT"):
                if token == "OUTPUT_FORMAT":
                    if stack or format_seen:
                        raise CaptureError("GNU OUTPUT_FORMAT must occur once at top level")
                    format_seen = True
                elif token == "AS_NEEDED":
                    if not stack or stack[-1] == "OUTPUT_FORMAT":
                        raise CaptureError("GNU AS_NEEDED requires an enclosing input list")
                elif stack:
                    raise CaptureError("GNU GROUP and INPUT require top level")
                pending = token
                continue
            if token == ")":
                if not stack or stack[-1] == "OUTPUT_FORMAT":
                    raise CaptureError("GNU linker script has an unmatched or empty list")
                stack.pop()
                continue
            if not stack or token == "(":
                raise CaptureError("GNU linker script uses an unsupported directive")
            if stack[-1] == "OUTPUT_FORMAT":
                if any(c not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-" for c in token):
                    raise CaptureError("GNU OUTPUT_FORMAT requires a checked scalar")
                if next(tokens, None) != ")":
                    raise CaptureError("GNU OUTPUT_FORMAT requires one scalar")
                stack.pop()
                continue
            if any(c in token for c in "*?[]{}$@\\"):
                raise CaptureError("GNU linker input uses an unsupported construct")
            if token.startswith("-l"):
                kind = "file" if token.startswith("-l:") else "library"
                name = token[3:] if kind == "file" else token[2:]
                if not name or "/" in name or name in (".", "..") or len(name.encode()) > 255:
                    raise CaptureError("GNU library input requires a bounded component")
            else:
                kind, name = "path", token
                parts = name.removeprefix("=").split("/")
                if token.startswith("-") or (token.startswith("=") and not token.startswith("=/")) or any(p in (".", "..") for p in parts) or any(p == "" for p in parts[1:]):
                    raise CaptureError("GNU file input requires a normalized path")
            budget.record(256 + 6 * len(name.encode()))
            result.append(LinkInput(kind, name, "AS_NEEDED" in stack))
        if pending is not None or stack or not result:
            raise CaptureError("GNU linker script has an unfinished or empty dependency list")
        budget.reserve(64 + 8 * len(result))
        return tuple(result)
