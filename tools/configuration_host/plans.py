"""Read bounded Clang expansions and map their paths to checked inventory inputs."""
from __future__ import annotations
import os
from .bounds import CaptureError
from .probe import MAX_OUTPUT

DIRECTORIES = {
    "-resource-dir": "resource", "-isysroot": "sysroot", "-syslibroot": "sysroot",
    "--sysroot": "sysroot", "-L": "library-search", "-F": "framework-search",
}
JOINED_DIRECTORIES = {
    "-resource-dir=": "resource", "--sysroot=": "sysroot",
    "-L": "library-search", "-F": "framework-search",
}
FILE_PREFIXES = ("-fdepfile-entry=", "--dynamic-linker=", "--ld-path=")
CWD_PREFIXES = ("-fdebug-compilation-dir=", "-fcoverage-compilation-dir=")
HEADERS = ("Apple clang version ", "Debian clang version ", "clang version ", "Target: ", "Thread model: ", "InstalledDir: ")


def driver_commands(raw, budget):
    if len(raw) > MAX_OUTPUT:
        raise CaptureError("driver expansion exceeds the probe output bound")
    # Decoded characters, split lines, quoted tokens and final retained rows
    # may coexist. Token/command counts are also checked before publication.
    with budget.scratch(4096 + 64 * 4096 + 16 * len(raw)):
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as error:
            raise CaptureError("driver expansion requires UTF-8") from error
        result, count = [], 0
        for line in text.splitlines():
            stripped = line.strip()
            if not stripped or stripped.startswith(HEADERS) or stripped == "(in-process)":
                continue
            if not line[0].isspace() or not stripped.startswith('"'):
                raise CaptureError("driver expansion has an unsupported diagnostic or record")
            budget.record(128)
            arguments = []
            at = 0
            while at < len(stripped):
                while at < len(stripped) and stripped[at].isspace():
                    at += 1
                if at == len(stripped):
                    break
                if stripped[at] != '"':
                    raise CaptureError("driver arguments require the retained quoted format")
                at += 1
                characters, length = [], 0
                while at < len(stripped) and stripped[at] != '"':
                    character = stripped[at]
                    at += 1
                    if character == "\\":
                        if at == len(stripped) or stripped[at] not in ('"', "\\"):
                            raise CaptureError("driver expansion has an unsupported escape")
                        character = stripped[at]
                        at += 1
                    length += len(character.encode())
                    if length > 4096 or character == "\0":
                        raise CaptureError("expanded driver argument exceeds its text bound")
                    characters.append(character)
                if at == len(stripped):
                    raise CaptureError("driver expansion has invalid quoting")
                at += 1
                if at < len(stripped) and not stripped[at].isspace():
                    raise CaptureError("driver arguments require whitespace separators")
                count += 1
                if count > 4096 or len(result) >= 16:
                    raise CaptureError("expanded driver command or argument limit exceeded")
                budget.reserve(64 + 6 * length)
                arguments.append("".join(characters))
            if not arguments or not os.path.isabs(arguments[0]):
                raise CaptureError("expanded driver executable requires an absolute path")
            result.append(tuple(arguments))
        if not result:
            raise CaptureError("driver did not expose any expanded command")
        return tuple(result)


def command(arguments, slots, file, directory, budget):
    """Callbacks return exact admitted inventory references for absolute paths."""
    with budget.scratch(6 * 4096 + 512):
        return _command(arguments, slots, file, directory, budget)


def _command(arguments, slots, file, directory, budget):
    if not arguments or len(arguments) > 4096 or len(slots) != 4 or set(slots.values()) != {"source", "object", "runtime", "output"}:
        raise CaptureError("driver mapping requires its four distinct private slots")
    if any(not os.path.isabs(value) for value in slots):
        raise CaptureError("native private slots must be absolute")
    budget.record(256 + 256 * len(arguments))
    executable = file(arguments[0], executable=True)
    mapped = []
    pending = None
    for argument in arguments[1:]:
        if len(argument) > 4096 or len(argument.encode()) > 4096 or "\0" in argument:
            raise CaptureError("expanded driver argument exceeds its text bound")
        if pending is not None:
            if not os.path.isabs(argument):
                raise CaptureError("native directory operands must be absolute")
            mapped.append({"inventory_directory": directory(argument, pending)})
            pending = None
            continue
        if argument in DIRECTORIES:
            mapped.append({"literal": argument})
            pending = DIRECTORIES[argument]
            continue
        if argument in slots:
            mapped.append({"slot": slots[argument]})
            continue
        prefix = next((prefix for prefix in JOINED_DIRECTORIES if argument.startswith(prefix)), None)
        if prefix:
            pathname = argument[len(prefix):]
            if not os.path.isabs(pathname):
                raise CaptureError("joined native directory operands must be absolute")
            reference = directory(pathname, JOINED_DIRECTORIES[prefix])
            mapped.append({"prefixed_directory": {"prefix": prefix, **reference}})
            continue
        if argument.startswith(tuple(DIRECTORIES)):
            raise CaptureError("unsupported joined native directory spelling")
        prefix = next((prefix for prefix in FILE_PREFIXES if argument.startswith(prefix)), None)
        if prefix:
            pathname = argument[len(prefix):]
            if not os.path.isabs(pathname) or pathname in slots:
                raise CaptureError("prefixed native file needs an inventory path")
            reference = file(pathname, executable=True) if prefix == "--ld-path=" else file(pathname)
            mapped.append({"prefixed_path": {"prefix": prefix, **reference}})
            continue
        prefix = next((prefix for prefix in CWD_PREFIXES if argument.startswith(prefix)), None)
        if prefix:
            if argument[len(prefix):] != "/":
                raise CaptureError("expanded native working directory differs from its fixed profile")
            mapped.append({"literal": argument})
            continue
        if os.path.isabs(argument):
            mapped.append({"inventory_path": file(argument)})
        elif "/" in argument or argument.startswith("@"):
            raise CaptureError("driver expansion has an unrecognized path-bearing argument")
        else:
            mapped.append({"literal": argument})
    if pending is not None:
        raise CaptureError("native directory option is missing its operand")
    return {"executable": executable, "arguments": mapped}


def requests(arguments, budget):
    """Return ordered linker library/framework queries, including GNU -l:name."""
    with budget.scratch(6 * 4096 + 512):
        return _requests(arguments, budget)


def _requests(arguments, budget):
    if len(arguments) > 4096:
        raise CaptureError("expanded driver argument limit exceeded")
    result = []
    at = 1
    while at < len(arguments):
        argument = arguments[at]
        if len(argument) > 4096 or len(argument.encode()) > 4096 or "\0" in argument:
            raise CaptureError("expanded driver argument exceeds its text bound")
        query = None
        if argument in ("-l", "-framework", "-weak_framework", "-reexport_framework"):
            at += 1
            if at == len(arguments):
                raise CaptureError("native library request is missing its name")
            query = {"library" if argument == "-l" else "framework": arguments[at]}
        elif argument.startswith("-l") and argument != "-lto_library":
            query = {"file" if argument.startswith("-l:") else "library": argument[3:] if argument.startswith("-l:") else argument[2:]}
        if query:
            value = next(iter(query.values()))
            if not value or len(value.encode()) > 255 or "/" in value or "\\" in value or "\0" in value or value in (".", ".."):
                raise CaptureError("native library request must be a bounded component")
            budget.record(256 + 6 * len(value.encode()))
            result.append(query)
        at += 1
    return result
