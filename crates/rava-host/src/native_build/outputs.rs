//! Output validation and publication (Design 65 section 5): every published
//! output is a regular file at its declared path, within its byte limit, and
//! of its declared format for the target. An object is a 64-bit arm64 Mach-O
//! object; a static archive is an `ar` archive whose members, apart from its
//! symbol table, are such objects. Validated outputs are copied create-only
//! into the run's `outputs/` directory.
use rava_source::native::*;
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

const MACHO_64: [u8; 4] = [0xcf, 0xfa, 0xed, 0xfe];
const CPU_TYPE_ARM64: u32 = 0x0100_000c;
const MH_OBJECT: u32 = 1;
const MH_EXECUTE: u32 = 2;

fn invalid_output(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::BuildFailed, detail)
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .map(|slice| u32::from_le_bytes(slice.try_into().expect("four bytes")))
}

/// A 64-bit Mach-O object for arm64.
pub fn arm64_object(bytes: &[u8]) -> bool {
    bytes.starts_with(&MACHO_64)
        && word(bytes, 4) == Some(CPU_TYPE_ARM64)
        && word(bytes, 12) == Some(MH_OBJECT)
}

/// A 64-bit Mach-O executable for arm64.
pub fn arm64_executable(bytes: &[u8]) -> bool {
    bytes.starts_with(&MACHO_64)
        && word(bytes, 4) == Some(CPU_TYPE_ARM64)
        && word(bytes, 12) == Some(MH_EXECUTE)
}

/// The object members of an `ar` archive by name, symbol tables left out;
/// None when the archive is malformed.
fn archive_objects(bytes: &[u8]) -> Option<Vec<(String, &[u8])>> {
    let mut rest = bytes.strip_prefix(b"!<arch>\n")?;
    let mut objects = Vec::new();
    while !rest.is_empty() {
        if rest.len() < 60 || &rest[58..60] != b"`\n" {
            return None;
        }
        let header = &rest[..60];
        let size = std::str::from_utf8(&header[48..58])
            .ok()
            .and_then(|text| text.trim().parse::<usize>().ok())?;
        let name = std::str::from_utf8(&header[..16]).unwrap_or("").trim_end();
        let member = rest.get(60..60usize.checked_add(size)?)?;
        // BSD long names: "#1/<length>" with the name at the start of the data.
        let (name, data) = match name
            .strip_prefix("#1/")
            .and_then(|n| n.parse::<usize>().ok())
        {
            Some(length) if length <= member.len() => {
                let long = std::str::from_utf8(&member[..length])
                    .unwrap_or("")
                    .trim_end_matches('\0');
                (long.to_string(), &member[length..])
            }
            Some(_) => return None,
            None => (name.trim_end_matches('/').to_string(), member),
        };
        if !name.starts_with("__.SYMDEF") && name != "/" && name != "//" {
            objects.push((name, data));
        }
        let advance = 60 + size + (size % 2);
        rest = rest.get(advance..).unwrap_or(&[]);
    }
    Some(objects)
}

/// An `ar` archive whose members are arm64 objects, apart from symbol tables.
pub fn arm64_archive(bytes: &[u8]) -> bool {
    archive_objects(bytes).is_some_and(|objects| {
        !objects.is_empty() && objects.iter().all(|(_, data)| arm64_object(data))
    })
}

/// Section types whose functions the loader runs before `main`.
const S_MOD_INIT_FUNC_POINTERS: u32 = 0x9;
const S_INIT_FUNC_OFFSETS: u32 = 0x16;
const LC_SEGMENT_64: u32 = 0x19;

/// Whether a 64-bit Mach-O object has a section of functions the loader runs
/// before `main`; None when its load commands are malformed.
fn has_initializers(object: &[u8]) -> Option<bool> {
    let commands = word(object, 16)?;
    let mut at = 32usize;
    for _ in 0..commands {
        let (command, size) = (word(object, at)?, word(object, at + 4)? as usize);
        if size < 8 || at.checked_add(size)? > object.len() {
            return None;
        }
        if command == LC_SEGMENT_64 {
            let sections = word(object, at + 64)? as usize;
            if 72 + sections.checked_mul(80)? > size {
                return None;
            }
            for section in 0..sections {
                let flags = word(object, at + 72 + section * 80 + 64)?;
                if matches!(flags & 0xff, S_MOD_INIT_FUNC_POINTERS | S_INIT_FUNC_OFFSETS) {
                    return Some(true);
                }
            }
        }
        at += size;
    }
    Some(false)
}

/// The archive members whose objects run functions before `main` (Design 61
/// N16: no native code runs before the program's entry). A malformed archive
/// or object is reported by name too.
pub fn initializer_members(bytes: &[u8]) -> Vec<String> {
    let Some(objects) = archive_objects(bytes) else {
        return vec!["(the archive is malformed)".into()];
    };
    objects
        .into_iter()
        .filter(|(_, data)| has_initializers(data) != Some(false))
        .map(|(name, _)| name)
        .collect()
}

/// Validate one declared output under `work` and copy it into `outputs`.
pub fn publish(
    work: &Path,
    outputs: &Path,
    output: &Output,
) -> Result<OutputIdentity, NativeError> {
    let source = work.join(&output.path);
    let metadata = fs::symlink_metadata(&source).map_err(|error| {
        invalid_output(format!("output {} was not produced: {error}", output.path))
    })?;
    if !metadata.is_file() {
        return Err(invalid_output(format!(
            "output {} is not a regular file",
            output.path
        )));
    }
    if metadata.len() > output.max_bytes {
        return Err(NativeError::new(
            NativeReason::BuildLimit,
            format!(
                "output {} has {} bytes; its limit is {}",
                output.path,
                metadata.len(),
                output.max_bytes
            ),
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&source)
        .and_then(|file| file.take(output.max_bytes + 1).read_to_end(&mut bytes))
        .map_err(|error| invalid_output(format!("cannot read output {}: {error}", output.path)))?;
    if bytes.len() as u64 > output.max_bytes {
        return Err(NativeError::new(
            NativeReason::BuildLimit,
            format!("output {} grew past its limit", output.path),
        ));
    }
    let valid = match output.kind {
        OutputKind::Object => arm64_object(&bytes),
        OutputKind::StaticArchive => arm64_archive(&bytes),
        OutputKind::Executable => arm64_executable(&bytes),
        OutputKind::Data => true,
    };
    if !valid {
        return Err(invalid_output(format!(
            "output {} is not a valid {} for aarch64-apple-darwin",
            output.path,
            match output.kind {
                OutputKind::Object => "arm64 Mach-O object",
                OutputKind::StaticArchive => "static archive of arm64 objects",
                OutputKind::Executable => "arm64 Mach-O executable",
                OutputKind::Data => "data file",
            }
        )));
    }
    let destination = outputs.join(&output.path);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            NativeError::new(NativeReason::PublicationFailed, error.to_string())
        })?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&destination)
        .map_err(|error| {
            NativeError::new(
                NativeReason::PublicationFailed,
                format!("cannot publish {}: {error}", output.path),
            )
        })?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| {
            NativeError::new(
                NativeReason::PublicationFailed,
                format!("cannot publish {}: {error}", output.path),
            )
        })?;
    let mode = if output.kind == OutputKind::Executable {
        0o555
    } else {
        0o444
    };
    fs::set_permissions(&destination, fs::Permissions::from_mode(mode))
        .map_err(|error| NativeError::new(NativeReason::PublicationFailed, error.to_string()))?;
    Ok(OutputIdentity {
        path: output.path.clone(),
        length: bytes.len() as u64,
        digest: digest_bytes(&bytes),
    })
}
