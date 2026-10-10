"""Bounded canonical objects shared by host catalog composition and delivery."""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
import re

from .bounds import CaptureError

MAX_OBJECTS = 4096
MAX_RECORDS = 65_536
MAX_TEXT = 4096
KINDS = frozenset(("semantic-sources", "private-bridge", "standard-catalog",
                   "artifact", "native-tool", "tool-data", "target-image",
                   "profile-settings", "qualification", "evidence"))
HEX = re.compile(r"[0-9a-f]{64}\Z")


def digest(value):
    if type(value) is not str or HEX.fullmatch(value) is None:
        raise CaptureError("catalog reference requires a SHA-256 digest")
    return value


def _string_size(value):
    if len(value) > MAX_TEXT:
        raise CaptureError("catalog text exceeds its bound")
    result, utf8 = 2, 0
    for character in value:
        code = ord(character)
        if 0xD800 <= code <= 0xDFFF:
            raise CaptureError("catalog text contains an unpaired surrogate")
        utf8 += 1 if code < 128 else 2 if code < 2048 else 3 if code < 65536 else 4
        result += (2 if character in '\"\\\b\f\n\r\t' else 6 if code < 32
                   else 1 if code < 128 else 6 if code <= 0xFFFF else 12)
    if utf8 > MAX_TEXT:
        raise CaptureError("catalog text exceeds its byte bound")
    return result


def measure(value, maximum):
    """Count canonical bytes and encoding scratch without materializing text."""
    nodes = 0

    def visit(item, depth):
        nonlocal nodes
        nodes += 1
        if depth > 64 or nodes > MAX_RECORDS:
            raise CaptureError("catalog canonical structure exceeds its bound")
        if item is None:
            size = 4
        elif type(item) is bool:
            size = 4 if item else 5
        elif type(item) is int and 0 <= item < 1 << 64:
            size = len(str(item))
        elif type(item) is str:
            size = _string_size(item)
        elif type(item) is list:
            if len(item) > MAX_RECORDS:
                raise CaptureError("catalog canonical collection exceeds its bound")
            size = 2 + max(0, len(item) - 1)
            for child in item:
                size += visit(child, depth + 1)
                if size > maximum:
                    raise CaptureError("catalog canonical bytes exceed their bound")
        elif type(item) is dict:
            if len(item) > MAX_RECORDS:
                raise CaptureError("catalog canonical collection exceeds its bound")
            size = 2 + max(0, len(item) - 1)
            for key, child in item.items():
                if type(key) is not str:
                    raise CaptureError("catalog object keys require text")
                size += _string_size(key) + 1 + visit(child, depth + 1)
                if size > maximum:
                    raise CaptureError("catalog canonical bytes exceed their bound")
        else:
            raise CaptureError("catalog canonical value is unsupported")
        if size > maximum:
            raise CaptureError("catalog canonical bytes exceed their bound")
        return size

    length = visit(value, 0) + 1
    if length > maximum:
        raise CaptureError("catalog canonical bytes exceed their bound")
    # Dictionary sorting, recursive iterator frames and the largest escaped text
    # coexist with the exact mutable destination and its immutable publication.
    return length, 64 * 1024 + 64 * nodes


def _chunks(value):
    if value is None:
        yield b"null"
    elif type(value) is bool:
        yield b"true" if value else b"false"
    elif type(value) is int:
        yield str(value).encode("ascii")
    elif type(value) is str:
        text = json.dumps(value, ensure_ascii=True)
        text = re.sub(r'(\\+)u007f', lambda match: match[1][:-1] + '\x7f'
                      if len(match[1]) % 2 else match[0], text)
        yield text.encode("ascii")
    else:
        mapping = type(value) is dict
        yield b"{" if mapping else b"["
        for index, key in enumerate(sorted(value) if mapping else value):
            if index:
                yield b","
            if mapping:
                yield from _chunks(key)
                yield b":"
                yield from _chunks(value[key])
            else:
                yield from _chunks(key)
        yield b"}" if mapping else b"]"


@dataclass(frozen=True)
class Encoded:
    data: bytes
    charge: int


def encode(value, budget, maximum=64 * 1024 * 1024):
    """Encode a borrowed, caller-admitted record; the returned bytes stay charged."""
    length, scratch = measure(value, maximum)
    charge = 64 + length
    budget.reserve(charge)
    try:
        with budget.scratch(length + scratch):
            output = bytearray(length)
            offset = 0
            for chunk in _chunks(value):
                end = offset + len(chunk)
                if end >= length:
                    raise CaptureError("catalog record changed during encoding")
                output[offset:end] = chunk
                offset = end
            if offset != length - 1:
                raise CaptureError("catalog record changed during encoding")
            output[offset] = 10
            result = bytes(output)
            del output, chunk
        return Encoded(result, charge)
    except BaseException:
        budget.release(charge)
        raise


@dataclass(frozen=True)
class Object:
    kind: str
    data: bytes
    references: tuple[tuple[str, str], ...]


class Objects:
    """Own immutable canonical buffers and their explicitly typed dependencies."""
    def __init__(self, budget):
        budget.reserve(256)
        self.budget, self.values = budget, {}
        self.evidence_bytes = 0

    def add(self, kind, value, references=()):
        if kind not in KINDS or kind == "evidence":
            raise CaptureError("canonical catalog object kind is unsupported")
        encoded = encode(value, self.budget)
        charge = encoded.charge
        try:
            identity, duplicate = self._retain(kind, encoded.data, references)
        except BaseException:
            del encoded
            self.budget.release(charge)
            raise
        del encoded
        if duplicate:
            self.budget.release(charge)
        return identity

    def evidence(self, data):
        if type(data) is not bytes or not data or len(data) > self.budget.limits.evidence:
            raise CaptureError("catalog evidence must be bounded nonempty bytes")
        charge = 64 + len(data)
        self.budget.reserve(charge)
        try:
            identity, duplicate = self._retain("evidence", data, ())
        except BaseException:
            self.budget.release(charge)
            raise
        if duplicate:
            self.budget.release(charge)
        return identity

    def _retain(self, kind, data, references):
        if type(references) is not tuple or len(references) > MAX_OBJECTS:
            raise CaptureError("catalog object reference count exceeds its bound")
        for reference in references:
            if type(reference) is not tuple or len(reference) != 2:
                raise CaptureError("catalog reference requires a kind and digest")
            reference_kind, identity = reference
            if reference_kind not in KINDS:
                raise CaptureError("catalog reference kind is unsupported")
            digest(identity)
        self.budget.hash(len(data))
        identity = hashlib.sha256(data).hexdigest()
        previous = self.values.get(identity)
        if previous is not None:
            if (previous.kind != kind or previous.data != data
                    or previous.references != tuple(references)):
                raise CaptureError("one catalog digest has conflicting roles or references")
            return identity, True
        if len(self.values) >= MAX_OBJECTS:
            raise CaptureError("catalog object count exceeds its bound")
        if kind == "evidence" and self.evidence_bytes + len(data) > self.budget.limits.evidence:
            raise CaptureError("catalog evidence total exceeds its bound")
        self.budget.record(512 + 160 * len(references))
        self.values[identity] = Object(kind, data, tuple(references))
        if kind == "evidence":
            self.evidence_bytes += len(data)
        return identity, False

    def closure(self, references):
        """Validate all typed edges and require every retained object to be used."""
        if len(references) > MAX_OBJECTS:
            raise CaptureError("catalog root reference count exceeds its bound")
        edges = len(references) + sum(len(value.references) for value in self.values.values())
        if edges > MAX_RECORDS:
            raise CaptureError("catalog edge count exceeds its bound")
        with self.budget.scratch(512 + 256 * len(self.values) + 128 * edges):
            pending = [(kind, identity, False) for kind, identity in references]
            states = {}
            while pending:
                kind, identity, leaving = pending.pop()
                value = self.values.get(identity)
                if value is None or value.kind != kind:
                    raise CaptureError("catalog reference is absent or has a different role")
                if leaving:
                    states[identity] = 2
                    continue
                state = states.get(identity, 0)
                if state == 1:
                    raise CaptureError("catalog object references contain a cycle")
                if state == 2:
                    continue
                states[identity] = 1
                pending.append((kind, identity, True))
                pending.extend((child_kind, child, False) for child_kind, child in value.references)
            if len(states) != len(self.values):
                raise CaptureError("catalog contains unreachable supplied objects")
            del pending, states

    def index(self):
        self.budget.reserve(64 + 384 * len(self.values))
        with self.budget.scratch(32 * len(self.values)):
            return [{"digest": identity, "kind": value.kind, "length": len(value.data)}
                    for identity, value in sorted(self.values.items())]
