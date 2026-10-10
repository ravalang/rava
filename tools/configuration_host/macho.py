"""Bounded selected dyld_info and per-process dyld image observations."""
from dataclasses import dataclass
import re
from .bounds import CaptureError
from .libraries import MAX_INPUT, MAX_SCALAR, MAX_TOKENS

UUID = r"[0-9A-F]{8}(?:-[0-9A-F]{4}){3}-[0-9A-F]{12}"
ATTRIBUTES = {"re-export", "weak-link", "delay-init", "upward", "lazy-load", "weak-lazy-load"}


@dataclass(frozen=True)
class Dependency:
    path: str
    attributes: tuple[str, ...]


@dataclass(frozen=True)
class MachInfo:
    path: str
    architecture: str
    platform: str
    minimum: str
    sdk: str
    uuid: str
    dependencies: tuple[Dependency, ...]
    rpaths: tuple[str, ...]


@dataclass(frozen=True)
class LoadedImage:
    path: str
    uuid: str


@dataclass(frozen=True)
class ProcessImages:
    images: tuple[LoadedImage, ...]
    delayed: tuple[str, ...]


def _size(raw):
    if not raw or len(raw) > MAX_INPUT or raw.count(b"\n") >= MAX_TOKENS:
        raise CaptureError("Mach-O observation exceeds its byte or row bound")
    return 8 * len(raw) + 128 * (raw.count(b"\n") + 1) + 32 * 1024


def _text(raw):
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as error:
        raise CaptureError("Mach-O observation requires UTF-8") from error
    if any(ord(c) < 32 and c not in "\n\t\r" for c in text):
        raise CaptureError("Mach-O observation has an unsupported control character")
    return text


def _retain(value, budget):
    if not value or len(value.encode()) > MAX_SCALAR:
        raise CaptureError("Mach-O observation scalar exceeds its bound")
    budget.record(128 + 6 * len(value.encode()))
    return value


def _path(value, budget, absolute=False):
    prefixes = ("/",) if absolute else ("/", "@rpath/", "@loader_path/", "@executable_path/")
    if not value.startswith(prefixes) or "\\" in value or any(ord(c) < 32 for c in value):
        raise CaptureError("Mach-O observation requires a supported image path")
    return _retain(value, budget)


def inspect(raw, budget, expected_path, architecture=None):
    """Read the selected slice and exact source pathname of one inspected image."""
    with budget.scratch(_size(raw)):
        lines = [line.strip() for line in _text(raw).splitlines() if line.strip()]
        if not lines:
            raise CaptureError("Mach-O inspector output is empty")
        heading = re.fullmatch(r"(.+) \[(arm64|arm64e)\]:", lines[0])
        if not heading or heading[1] != expected_path or (architecture and heading[2] != architecture):
            raise CaptureError("Mach-O inspector slice or pathname differs from selection")
        position = 1

        def take(expected=None):
            nonlocal position
            if position == len(lines):
                raise CaptureError("Mach-O inspector output is truncated")
            value = lines[position]
            position += 1
            if expected is not None and " ".join(value.split()) != expected:
                raise CaptureError("unsupported Mach-O inspector section or heading")
            return value

        take("-platform:")
        take("platform minOS sdk")
        platform = re.fullmatch(r"(macOS|zippered\(macOS/Catalyst\))\s+([0-9]+(?:\.[0-9]+){1,2})\s+([0-9]+(?:\.[0-9]+){1,2})", take())
        if not platform:
            raise CaptureError("unsupported Mach-O platform or version")
        take("-uuid:")
        identity = take()
        if not re.fullmatch(UUID, identity):
            raise CaptureError("Mach-O image UUID is malformed")
        take("-linked_dylibs:")
        take("attributes load path")
        dependencies, rpaths, seen = [], [], set()
        while position < len(lines) and lines[position] != "-rpaths:":
            value = take()
            match = re.fullmatch(r"(?:(.*?)\s+)?((?:/|@rpath/|@loader_path/|@executable_path/).+)", value)
            if not match:
                raise CaptureError("unsupported Mach-O dependency row")
            attributes = () if match[1] is None else tuple(match[1].split())
            if len(set(attributes)) != len(attributes) or not set(attributes) <= ATTRIBUTES:
                raise CaptureError("unsupported Mach-O dependency attributes")
            path = match[2]
            if path in seen:
                raise CaptureError("Mach-O dependency path is repeated")
            seen.add(path)
            budget.record(256 + 64 * len(attributes))
            dependencies.append(Dependency(_path(path, budget), attributes))
        if position < len(lines):
            take("-rpaths:")
            while position < len(lines):
                value = take()
                if value in rpaths:
                    raise CaptureError("Mach-O RPATH is repeated")
                rpaths.append(_path(value, budget))
        budget.record(512 + 8 * (len(dependencies) + len(rpaths)))
        return MachInfo(_path(heading[1], budget, True), _retain(heading[2], budget),
                        *(_retain(platform[i], budget) for i in (1, 2, 3)),
                        _retain(identity, budget), tuple(dependencies), tuple(rpaths))


def loader_trace(raw, budget):
    """Normalize process IDs while retaining each process's ordered image map."""
    with budget.scratch(_size(raw)):
        processes = {}
        for line in _text(raw).splitlines():
            if line.startswith("dyld:"):
                raise CaptureError("dyld trace requires a process identity")
            if not line.startswith("dyld["):
                continue
            prefix = re.fullmatch(r"dyld\[([1-9][0-9]{0,9})\]: (.+)", line)
            if not prefix or int(prefix[1]) > 0xFFFFFFFF:
                raise CaptureError("dyld trace process identity is malformed")
            process = prefix[1]
            image = re.fullmatch(r"<(" + UUID + r")> (/.+)", prefix[2])
            if image:
                if process not in processes:
                    budget.record(512)
                    processes[process] = ([], [], set())
                images, _, paths = processes[process]
                if image[2] in paths:
                    raise CaptureError("dyld trace image path is repeated")
                paths.add(image[2])
                budget.record(256)
                images.append(LoadedImage(_path(image[2], budget, True), _retain(image[1], budget)))
                continue
            delayed = prefix[2].removeprefix("move loaded to delayed: ")
            if delayed == prefix[2] or process not in processes or "/" in delayed:
                raise CaptureError("unsupported dyld trace state row")
            images, names, _ = processes[process]
            matches = [image.path for image in images if image.path.rsplit("/", 1)[-1] == delayed]
            if len(matches) != 1 or matches[0] in names:
                raise CaptureError("dyld delayed image requires one distinct prior image")
            names.append(_retain(matches[0], budget))
        if not processes:
            raise CaptureError("dyld trace has no process image map")
        budget.record(256 + 128 * len(processes))
        return tuple(ProcessImages(tuple(images), tuple(delayed)) for images, delayed, _ in processes.values())
