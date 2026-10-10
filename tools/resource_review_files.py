"""Independent filesystem cases with externally checked contents and receipts."""
from __future__ import annotations
from dataclasses import dataclass
import hashlib
from typing import Tuple
from resource_review_cases import main
from value_qualification import literal

CONTENT='Olá, Rava!\n😀\x00end'
CONTENT_BYTES=CONTENT.encode('utf-8')
CONTENT_HASH=hashlib.sha256(CONTENT_BYTES).hexdigest()
OLD_BYTES=b'original content'
OLD_HASH=hashlib.sha256(OLD_BYTES).hexdigest()


def save_source(*,replace=False,existing=False,persistence='written',expected_hash=OLD_HASH):
    operation='replace file' if replace else 'save file'
    expected=', expected: '+literal(expected_hash) if replace else ''
    call='call '+operation+'(content: call encode utf8(from: '+literal(CONTENT)+'), to: destination'+expected+', using: output)'
    valid='receipt.byte_count is '+str(len(CONTENT_BYTES))+' and receipt.content_hash is '+literal(CONTENT_HASH)
    if persistence=='durable':valid+=' and receipt.persistence is Persistence.Durable'
    elif persistence=='written':valid+=' and (receipt.persistence is Persistence.Written or receipt.persistence is Persistence.Durable)'
    good='false' if existing else valid
    bad='issue is FileWriteIssue.AlreadyExists' if existing else 'false'
    body='return when call path(value: "result.bin")\n  is perfect with destination then\n    yield when '+call+'\n      is perfect with receipt then\n        yield '+good+'\n      is imperfect with issue then\n        yield '+bad+'\n  is imperfect with issue then\n    yield false'
    return main(body,'Bool','FileWrite','output of FileWrite')


def save_failure_source(case='TooLarge',replace=False,expected_hash=OLD_HASH):
    operation='replace file' if replace else 'save file'
    expected=', expected: '+literal(expected_hash) if replace else ''
    call='call '+operation+'(content: call encode utf8(from: '+literal(CONTENT)+'), to: destination'+expected+', using: output)'
    body='return when call path(value: "result.bin")\n  is perfect with destination then\n    yield when '+call+'\n      is perfect with receipt then\n        yield false\n      is imperfect with issue then\n        yield issue is FileWriteIssue.'+case+'\n  is imperfect with issue then\n    yield false'
    return main(body,'Bool','FileWrite','output of FileWrite')


def read_source(*,failure=False,malformed=False):
    if malformed:
        success='yield when call decode utf8(from: content)\n          is perfect with decoded then\n            yield false\n          is imperfect with issue then\n            yield issue is DecodeIssue.MalformedUtf8'
    else:
        success='yield false' if failure else 'yield content is call encode utf8(from: '+literal(CONTENT)+')'
    bad='yield true' if failure else 'yield false'
    body='return when call path(value: "result.bin")\n  is perfect with source then\n    yield when call read file(from: source, using: input)\n      is perfect with content then\n        '+success+'\n      is imperfect with issue then\n        '+bad+'\n  is imperfect with issue then\n    yield false'
    return main(body,'Bool','FileRead','input of FileRead')


def quota_source():
    body='''return when call path(value: "first.bin")
  is perfect with first then
    yield when call path(value: "second.bin")
      is perfect with second then
        yield when call save file(content: call encode utf8(from: "123456"), to: first, using: output)
          is perfect with receipt then
            yield when call save file(content: call encode utf8(from: "abcdef"), to: second, using: output)
              is perfect with other then
                yield false
              is imperfect with issue then
                yield issue is FileWriteIssue.TooLarge
          is imperfect with issue then
            yield false
      is imperfect with issue then
        yield false
  is imperfect with issue then
    yield false'''
    return main(body,'Bool','FileWrite','output of FileWrite')


def nested_source():
    return save_source().replace('"result.bin"','"nested/result.bin"')


@dataclass(frozen=True)
class FileCase:
    name: str
    source: str
    kind: str
    setup: str
    limit: int=4096
    persistence: str='written'
    granted: bool=True
    success: bool=True
    rules: Tuple[str,...]=('R053','R054','R056')
    environment: Tuple[Tuple[str,str],...]=()


def stream_open_close_source():
    body='return when call path(value: "result.bin")\n  is perfect with source then\n    yield when call open file stream(from: source, using: input)\n      is perfect with stream then\n        yield when call close stream(stream: stream)\n          is perfect with done then\n            yield true\n          is imperfect with issue then\n            yield false\n      is imperfect with issue then\n        yield false\n  is imperfect with issue then\n    yield false'
    return main(body,'Bool','FileRead, State','input of FileRead')


def file_cases():
    return [
        FileCase('write_verified_receipt',save_source(),'file-write','empty'),
        FileCase('write_durable_receipt',save_source(persistence='durable'),'file-write','empty',persistence='durable'),
        FileCase('write_accepted_actual_receipt',save_source(persistence='accepted'),'file-write','empty',persistence='accepted'),
        FileCase('write_create_collision_preserves_original',save_source(existing=True),'file-write','existing'),
        FileCase('write_hardlink_collision_preserves_inode',save_source(existing=True),'file-write','hardlink'),
        FileCase('write_exact_byte_limit',save_source(),'file-write','empty',limit=len(CONTENT_BYTES)),
        FileCase('write_one_byte_over_limit',save_failure_source(),'file-write','empty',limit=len(CONTENT_BYTES)-1),
        FileCase('write_cumulative_grant_budget',quota_source(),'file-write','quota',limit=10),
        FileCase('replace_expected_content',save_source(replace=True),'file-write','replace'),
        FileCase('replace_hardlink_is_denied_and_preserves_both_names',save_failure_source('Denied',replace=True),'file-write','replace_hardlink'),
        FileCase('replace_stale_hash_preserves_file',save_failure_source('Conflict',replace=True,expected_hash='0'*64),'file-write','existing'),
        FileCase('read_exact_bytes',read_source(),'file-read','read'),
        FileCase('read_exact_byte_limit',read_source(),'file-read','read',limit=len(CONTENT_BYTES)),
        FileCase('read_one_byte_over_limit',read_source(failure=True),'file-read','read',limit=len(CONTENT_BYTES)-1),
        FileCase('read_missing_file',read_source(failure=True),'file-read','empty'),
        FileCase('read_malformed_utf8',read_source(malformed=True),'file-read','invalid_utf8'),
        FileCase('read_external_symlink',read_source(failure=True),'file-read','symlink'),
        FileCase('read_fifo_is_bounded',read_source(failure=True),'file-read','fifo'),
        FileCase('read_directory_rejected',read_source(failure=True),'file-read','directory'),
        FileCase('write_missing_grant_has_no_effect',save_source(),'file-write','empty',granted=False,success=False),
        FileCase('read_missing_grant',read_source(),'file-read','read',granted=False,success=False),
        FileCase('write_nested_directory',nested_source(),'file-write','nested'),
        FileCase('file_stream_open_is_lazy',stream_open_close_source(),'file-read','large_stream',limit=1048576,rules=('R052','R054'),environment=(('RAVA_MAX_HEAP_BYTES','65536'),('RAVA_MAX_VALUES','512'))),
    ]
