"""Bounded readers for the selected GNU ELF inspector and glibc loader."""
from dataclasses import dataclass
import re
from .bounds import CaptureError
from .libraries import MAX_INPUT, MAX_SCALAR, MAX_TOKENS

HEADERS = {
    "Magic", "Class", "Data", "Version", "OS/ABI", "ABI Version", "Type", "Machine",
    "Entry point address", "Start of program headers", "Start of section headers", "Flags",
    "Size of this header", "Size of program headers", "Number of program headers",
    "Size of section headers", "Number of section headers", "Section header string table index",
}
DYNAMIC = {
    "DEBUG", "FINI", "FINI_ARRAY", "FINI_ARRAYSZ", "FLAGS", "FLAGS_1", "GNU_HASH", "HASH",
    "INIT", "INIT_ARRAY", "INIT_ARRAYSZ", "PREINIT_ARRAY", "PREINIT_ARRAYSZ", "JMPREL",
    "NULL", "PLTGOT", "PLTREL", "PLTRELSZ", "REL", "RELCOUNT", "RELENT", "RELSZ",
    "RELA", "RELACOUNT", "RELAENT", "RELASZ", "RELR", "RELRENT", "RELRSZ", "STRSZ",
    "STRTAB", "SYMENT", "SYMTAB", "VERDEF", "VERDEFNUM", "VERNEED", "VERNEEDNUM",
    "VERSYM", "BIND_NOW", "SYMBOLIC", "TEXTREL", "TLSDESC_PLT", "TLSDESC_GOT",
    "AARCH64_BTI_PLT", "AARCH64_PAC_PLT", "AARCH64_VARIANT_PCS",
}
PROGRAM_TYPES = {"PHDR", "INTERP", "LOAD", "DYNAMIC", "NOTE", "TLS", "GNU_EH_FRAME",
                 "GNU_STACK", "GNU_RELRO", "GNU_PROPERTY"}


@dataclass(frozen=True)
class ElfInfo:
    kind: str
    needed: tuple[str, ...]
    interpreter: str | None
    soname: str | None
    rpath: str | None
    runpath: str | None


@dataclass(frozen=True)
class LoadedFile:
    name: str
    path: str
    requested_path: str | None = None


def _size(raw):
    if not raw or len(raw) > MAX_INPUT or raw.count(b"\n") >= MAX_TOKENS:
        raise CaptureError("ELF inspection exceeds its input or row bound")
    return 8 * len(raw) + 128 * (raw.count(b"\n") + 1) + 32 * 1024


def _text(raw):
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as error:
        raise CaptureError("ELF inspection requires UTF-8") from error
    if any(ord(c) < 32 and c not in "\n\t\r" for c in text):
        raise CaptureError("ELF inspection has an unsupported control character")
    return text


def _retain(value, budget):
    if not value or len(value.encode()) > MAX_SCALAR:
        raise CaptureError("ELF inspection scalar exceeds its bound")
    budget.record(128 + 6 * len(value.encode()))
    return value


def _name(value, budget):
    if not re.fullmatch(r"[A-Za-z0-9_.+\-]+", value) or value in (".", ".."):
        raise CaptureError("ELF dependency requires a bounded library name")
    return _retain(value, budget)


def _absolute(value, budget):
    if not value.startswith("/") or "\\" in value:
        raise CaptureError("ELF dependency requires an absolute path")
    return _retain(value, budget)


def readelf(raw, budget):
    """Read one ELF64 little-endian AArch64 file, preserving dependency facts."""
    with budget.scratch(_size(raw)):
        return _readelf(_text(raw), budget)


def _readelf(text, budget):
    section = None
    header, facts, needed, seen = {}, {}, [], set()
    dynamic = False
    versions, programs, segments, tags = [], [], [], set()
    expected_dynamic, dynamic_count, terminated = 0, 0, False
    program_heading, segment_heading, dynamic_heading = False, False, False
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        if line == "ELF Header:" and section is None:
            section = "header"
            continue
        if section == "header" and line == "Program Headers:":
            section = "program"
            continue
        if section == "program" and line == "Section to Segment mapping:":
            section = "segments"
            continue
        if section == "header" and line == "There are no program headers in this file.":
            section = "segments"
            continue
        if section == "segments" and line == "There is no dynamic section in this file.":
            section = "done"
            continue
        if section == "segments" and re.fullmatch(r"Dynamic section at offset 0x[0-9a-f]+ contains [0-9]+ entries:", line):
            section, dynamic = "dynamic", True
            expected_dynamic = int(line.split()[-2])
            if not 1 <= expected_dynamic < MAX_TOKENS:
                raise CaptureError("ELF dynamic row count exceeds its bound")
            continue
        if section == "header":
            key, separator, value = line.partition(":")
            value = value.strip()
            if not separator or key not in HEADERS or (key in header and key != "Version"):
                raise CaptureError("unsupported or repeated ELF header field")
            if key == "Version":
                versions.append(value)
                if len(versions) > 2:
                    raise CaptureError("ELF version field is repeated")
            header[key] = value
        elif section == "program":
            if line == "Type           Offset   VirtAddr           PhysAddr           FileSiz  MemSiz   Flg Align" and not program_heading:
                program_heading = True
                continue
            match = re.fullmatch(r"\[Requesting program interpreter: (.+)\]", line)
            if match:
                if "interpreter" in facts or not programs or programs[-1] != "INTERP":
                    raise CaptureError("ELF program interpreter is repeated")
                facts["interpreter"] = _absolute(match[1], budget)
            elif line.split(None, 1)[0] not in PROGRAM_TYPES or not re.fullmatch(r"[A-Z_]+\s+(?:0x[0-9a-f]+\s+){5}[RWE ]+\s+0x[0-9a-f]+", line):
                raise CaptureError("unsupported ELF program header row")
            else:
                if not program_heading:
                    raise CaptureError("ELF program heading is absent")
                programs.append(line.split(None, 1)[0])
        elif section == "segments":
            if line == "Segment Sections..." and not segment_heading:
                segment_heading = True
            elif segment_heading and re.fullmatch(r"[0-9]+(?:\s+[.A-Za-z0-9_\-]+)*", line):
                segments.append(int(line.split()[0]))
            else:
                raise CaptureError("unsupported ELF section mapping row")
        elif section == "dynamic":
            if line == "Tag        Type                         Name/Value" and not dynamic_heading:
                dynamic_heading = True
                continue
            if not dynamic_heading or terminated:
                raise CaptureError("ELF dynamic rows are outside their table")
            match = re.fullmatch(r"0x[0-9a-f]+\s+\(([A-Z0-9_]+)\)\s+(.+)", line)
            if not match:
                raise CaptureError("unsupported ELF dynamic row")
            tag, value = match[1], match[2]
            dynamic_count += 1
            if tag != "NEEDED" and tag in tags:
                raise CaptureError("ELF dynamic singleton is repeated")
            tags.add(tag)
            if tag == "NULL":
                if value != "0x0":
                    raise CaptureError("ELF NULL terminator is invalid")
                terminated = True
            if tag in ("NEEDED", "SONAME", "RPATH", "RUNPATH"):
                labels = {"NEEDED":"Shared library", "SONAME":"Library soname", "RPATH":"Library rpath", "RUNPATH":"Library runpath"}
                prefix = labels[tag] + ": ["
                if not value.startswith(prefix) or not value.endswith("]"):
                    raise CaptureError("malformed ELF dynamic dependency")
                value = value[len(prefix):-1]
                if tag == "NEEDED":
                    name = _name(value, budget)
                    if name in seen:
                        raise CaptureError("ELF dependency is repeated")
                    seen.add(name); needed.append(name)
                else:
                    if tag.lower() in facts:
                        raise CaptureError("ELF dynamic singleton is repeated")
                    facts[tag.lower()] = _name(value, budget) if tag == "SONAME" else _retain(value, budget)
            elif tag not in DYNAMIC:
                raise CaptureError("unsupported ELF dynamic dependency directive")
        else:
            raise CaptureError("unsupported ELF inspector output")
    kind = header.get("Type", "").split(" ", 1)[0]
    if (set(header) != HEADERS or header.get("Class") != "ELF64"
            or header.get("Data") != "2's complement, little endian"
            or header.get("Machine") != "AArch64" or kind not in ("REL", "DYN", "EXEC")
            or not header.get("Magic", "").startswith("7f 45 4c 46 02 01 01 ")
            or section not in ("done", "dynamic") or (kind == "REL" and dynamic)
            or versions != ["1 (current)", "0x1"]
            or header.get("Number of program headers") != str(len(programs))
            or segments != list(range(len(programs)))
            or programs.count("INTERP") != int("interpreter" in facts)
            or programs.count("DYNAMIC") != int(dynamic)
            or (dynamic and (not terminated or dynamic_count != expected_dynamic))):
        raise CaptureError("ELF target, kind or complete inspection differs from the selected profile")
    budget.record(256 + 8 * len(needed))
    return ElfInfo(kind, tuple(needed), **{key:facts.get(key) for key in ("interpreter","soname","rpath","runpath")})


def loader_list(raw, budget):
    """Read one executable's actual loader map; ASLR addresses stay in raw evidence."""
    with budget.scratch(_size(raw)):
        result, names, header, virtual = [], set(), False, False
        for index, line in enumerate(_text(raw).splitlines()):
            if not line.strip():
                raise CaptureError("loader mapping has an empty row")
            match = re.fullmatch(r"\s*(.*?)\s+\(0x[0-9a-f]+\)\s*", line)
            if not match:
                raise CaptureError("loader mapping is unresolved or malformed")
            row = match[1]
            if not row:
                if index != 0 or header:
                    raise CaptureError("unnamed loader heading must occur once at the start")
                header = True
                continue
            if row == "linux-vdso.so.1":
                if virtual:
                    raise CaptureError("virtual loader row is repeated")
                virtual = True
                continue
            if " => " in row:
                name, pathname = row.split(" => ", 1)
            else:
                pathname = row
                name = row.rsplit("/", 1)[-1]
            requested = _absolute(name, budget) if name.startswith("/") else None
            name = name.rsplit("/", 1)[-1] if requested else name
            name, pathname = _name(name, budget), _absolute(pathname, budget)
            if name in names:
                raise CaptureError("loader dependency name is repeated")
            names.add(name)
            budget.record(128)
            result.append(LoadedFile(name, pathname, requested))
        if not result:
            raise CaptureError("loader did not expose any file dependencies")
        budget.reserve(64 + 8 * len(result))
        return tuple(result)


def loader_diagnostics(raw, budget):
    """Retain selected loader policy, removing only address-valued auxv fields."""
    import json
    with budget.scratch(_size(raw)):
        result, auxv = {}, {}
        for line in _text(raw).splitlines():
            key, separator, value = line.partition('=')
            if not separator or key in result or not re.fullmatch(r'[a-zA-Z_][a-zA-Z0-9_.]*(?:\[0x[0-9a-f]+\])?(?:\.[a-z_]+)?', key):
                raise CaptureError('loader policy has an unknown or repeated key')
            if not key.startswith(('dl_', 'dso.', 'env[', 'env_filtered[', 'path.', 'version.', 'auxv[', 'uname.')):
                raise CaptureError('loader policy has an unsupported key family')
            if value.startswith('"'):
                try:
                    parsed = json.loads(value)
                except ValueError as error:
                    raise CaptureError('loader policy string is malformed') from error
                if not isinstance(parsed, str):
                    raise CaptureError('loader policy requires a string scalar')
            elif re.fullmatch('0x[0-9a-f]+', value):
                parsed = int(value, 16)
            else:
                raise CaptureError('loader policy scalar is malformed')
            _retain(key, budget); _retain(value, budget)
            result[key] = parsed
            match = re.fullmatch(r'auxv\[(0x[0-9a-f]+)\]\.(a_type|a_val)', key)
            if match:
                auxv.setdefault(int(match[1], 16), {})[match[2]] = key
        if set(auxv) != set(range(len(auxv))) or not auxv:
            raise CaptureError('loader auxiliary vector is incomplete')
        supported = {3,4,5,6,7,8,9,11,12,13,14,15,16,17,23,25,26,31,33,51}
        kinds = set()
        for fields in auxv.values():
            if set(fields) != {'a_type', 'a_val'}:
                raise CaptureError('loader auxiliary row is incomplete')
            kind = result[fields['a_type']]
            if kind not in supported or kind in kinds:
                raise CaptureError('loader auxiliary type is unsupported or repeated')
            kinds.add(kind)
            if kind in {3,7,9,25,33}:
                if not isinstance(result[fields['a_val']], int):
                    raise CaptureError('loader address auxiliary value is malformed')
                result[fields['a_val']] = '<address>'
        if 'dl_string_platform' in result:
            result['dl_string_platform'] = '<address>'
        if (result.get('dl_platform') != 'aarch64' or result.get('uname.machine') != 'aarch64'
                or result.get('uname.sysname') != 'Linux'
                or not all(key in result for key in ('path.rtld', 'path.sysconfdir', 'version.version', 'dl_hwcap', 'dl_hwcap2'))
                or not all(isinstance(result.get(key), str) for key in ('path.rtld', 'path.sysconfdir', 'version.version'))):
            raise CaptureError('loader policy target or required fields differ')
        budget.reserve(128 + 64 * len(result))
        return tuple(sorted(result.items()))
