//! Reading the permission description from a built executable without running it. The
//! reader parses only the file's headers and load commands or section headers, reads no more
//! than the description itself, and refuses anything ambiguous.
use super::description::{Description, MAXIMUM_DESCRIPTION_BYTES};
use crate::HostError;
use rava_source::diagnostic::Reason;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

/// The Mach-O segment and section `rava build` writes the description to.
pub const MACHO_SEGMENT: &str = "__RAVA";
pub const MACHO_SECTION: &str = "__perms";
/// The ELF section `rava build` writes the description to.
pub const ELF_SECTION: &str = ".rava.perms";

/// Header and command bytes read before the description is located.
const MAXIMUM_HEADERS: usize = 4 << 20;

fn refuse(problem: impl Into<String>) -> HostError {
    HostError::requirement(
        Reason::GrantRequest,
        "read the permission description",
        problem,
        "Launch a program built by this toolchain; a launch never guesses what a program needs.",
    )
}

/// The description embedded in the executable at `path`.
pub fn read_description(path: &Path) -> Result<Description, HostError> {
    let mut file = File::open(path)
        .map_err(|error| HostError::io("open the executable", Some(path), &error))?;
    let bytes = section(&mut file).map_err(|error| match error {
        Located::Host(error) => error,
        Located::Io(error) => HostError::io("read the executable", Some(path), &error),
    })?;
    Description::decode(&bytes)
}

enum Located {
    Host(HostError),
    Io(std::io::Error),
}
impl From<std::io::Error> for Located {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<HostError> for Located {
    fn from(error: HostError) -> Self {
        Self::Host(error)
    }
}

fn read_at(file: &mut File, offset: u64, length: usize) -> Result<Vec<u8>, Located> {
    let mut bytes = vec![0; length];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}
fn name(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

fn section(file: &mut File) -> Result<Vec<u8>, Located> {
    let length = file.metadata()?.len();
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)
        .map_err(|_| refuse("The file is too short to be an executable."))?;
    let (offset, size) = match magic {
        [0xcf, 0xfa, 0xed, 0xfe] => macho(file)?,
        [0x7f, b'E', b'L', b'F'] => elf(file)?,
        [0xca, 0xfe, 0xba, 0xbe] | [0xbe, 0xba, 0xfe, 0xca] => {
            return Err(refuse(
                "A universal binary holds several programs; launch one architecture's program.",
            )
            .into());
        }
        _ => return Err(refuse("The file is not a 64-bit Mach-O or ELF executable.").into()),
    };
    if size > MAXIMUM_DESCRIPTION_BYTES as u64 {
        return Err(refuse(format!(
            "The permission description is {size} bytes, above the {MAXIMUM_DESCRIPTION_BYTES}-byte limit."
        ))
        .into());
    }
    if offset.checked_add(size).is_none_or(|end| end > length) {
        return Err(refuse("The permission description lies outside the file.").into());
    }
    read_at(file, offset, size as usize)
}

/// A one-architecture, little-endian 64-bit Mach-O file.
fn macho(file: &mut File) -> Result<(u64, u64), Located> {
    let header = read_at(file, 0, 32)?;
    let commands = u32_at(&header, 16).unwrap_or(0) as usize;
    let size = u32_at(&header, 20).unwrap_or(0) as usize;
    if size > MAXIMUM_HEADERS {
        return Err(refuse("The executable's load commands are too large to inspect.").into());
    }
    let table = read_at(file, 32, size)?;
    let mut found = Vec::new();
    let mut at = 0usize;
    for _ in 0..commands {
        let (Some(command), Some(length)) = (u32_at(&table, at), u32_at(&table, at + 4)) else {
            return Err(refuse("The executable's load commands are malformed.").into());
        };
        let length = length as usize;
        if length < 8 || at + length > table.len() {
            return Err(refuse("The executable's load commands are malformed.").into());
        }
        // LC_SEGMENT_64: the segment's sections follow its 72-byte header, 80 bytes each.
        if command == 0x19 {
            let segment = &table[at..at + length];
            let sections = u32_at(segment, 64).unwrap_or(0) as usize;
            if 72 + sections * 80 > length {
                return Err(refuse("The executable's load commands are malformed.").into());
            }
            for index in 0..sections {
                let s = &segment[72 + index * 80..72 + (index + 1) * 80];
                if name(&s[16..32]) == MACHO_SEGMENT.as_bytes()
                    && name(&s[0..16]) == MACHO_SECTION.as_bytes()
                {
                    found.push((
                        u64::from(u32_at(s, 48).unwrap_or(0)),
                        u64_at(s, 40).unwrap_or(0),
                    ));
                }
            }
        }
        at += length;
    }
    one(found)
}

/// A little-endian 64-bit ELF file.
fn elf(file: &mut File) -> Result<(u64, u64), Located> {
    let header = read_at(file, 0, 64)?;
    if header[4] != 2 || header[5] != 1 {
        return Err(refuse("The ELF file is not 64-bit little-endian.").into());
    }
    let malformed = || Located::from(refuse("The executable's section headers are malformed."));
    let table_offset = u64_at(&header, 0x28).ok_or_else(malformed)?;
    let entry_size = u16_at(&header, 0x3a).ok_or_else(malformed)? as usize;
    let count = u16_at(&header, 0x3c).ok_or_else(malformed)? as usize;
    let names_index = u16_at(&header, 0x3e).ok_or_else(malformed)? as usize;
    if entry_size < 64 || count.saturating_mul(entry_size) > MAXIMUM_HEADERS || names_index >= count
    {
        return Err(malformed());
    }
    let table = read_at(file, table_offset, count * entry_size)?;
    let entry = |index: usize| &table[index * entry_size..(index + 1) * entry_size];
    let names_entry = entry(names_index);
    let names_offset = u64_at(names_entry, 24).ok_or_else(malformed)?;
    let names_size = u64_at(names_entry, 32).ok_or_else(malformed)? as usize;
    if names_size > MAXIMUM_HEADERS {
        return Err(malformed());
    }
    let names = read_at(file, names_offset, names_size)?;
    let mut found = Vec::new();
    for index in 0..count {
        let s = entry(index);
        let at = u32_at(s, 0).ok_or_else(malformed)? as usize;
        if names.get(at..).map(name) == Some(ELF_SECTION.as_bytes()) {
            found.push((
                u64_at(s, 24).ok_or_else(malformed)?,
                u64_at(s, 32).ok_or_else(malformed)?,
            ));
        }
    }
    one(found)
}

fn one(found: Vec<(u64, u64)>) -> Result<(u64, u64), Located> {
    match found[..] {
        [one] => Ok(one),
        [] => Err(refuse("The executable carries no permission description.").into()),
        _ => Err(refuse("The executable carries more than one permission description.").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write(bytes: &[u8]) -> (tempfile_path::Path, ()) {
        let path = tempfile_path::Path::new();
        std::fs::File::create(&path.0)
            .unwrap()
            .write_all(bytes)
            .unwrap();
        (path, ())
    }

    mod tempfile_path {
        use std::sync::atomic::{AtomicU64, Ordering};
        pub struct Path(pub std::path::PathBuf);
        impl Path {
            pub fn new() -> Self {
                static NEXT: AtomicU64 = AtomicU64::new(0);
                Self(std::env::temp_dir().join(format!(
                    "rava-description-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                )))
            }
        }
        impl Drop for Path {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
    }

    const DESCRIPTION: &[u8] =
        br#"{"arguments":false,"entry":"main","grants":[],"language":"0.0.1","schema":1}"#;

    /// A minimal ELF64 file: a header, the description, a section name table and three
    /// section headers (null, the description, the names).
    fn elf_file(sections: &[&str]) -> Vec<u8> {
        let mut names = vec![0u8];
        let mut offsets = Vec::new();
        for section in sections {
            offsets.push(names.len() as u32);
            names.extend_from_slice(section.as_bytes());
            names.push(0);
        }
        offsets.push(names.len() as u32);
        names.extend_from_slice(b".shstrtab\0");
        let data_offset = 64u64;
        let names_offset = data_offset + DESCRIPTION.len() as u64;
        let table_offset = names_offset + names.len() as u64;
        let count = sections.len() + 2;
        let mut file = vec![0u8; 64];
        file[..4].copy_from_slice(b"\x7fELF");
        file[4] = 2;
        file[5] = 1;
        file[0x28..0x30].copy_from_slice(&table_offset.to_le_bytes());
        file[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
        file[0x3c..0x3e].copy_from_slice(&(count as u16).to_le_bytes());
        file[0x3e..0x40].copy_from_slice(&((count - 1) as u16).to_le_bytes());
        file.extend_from_slice(DESCRIPTION);
        file.extend_from_slice(&names);
        file.extend_from_slice(&[0u8; 64]);
        let header = |name: u32, offset: u64, size: u64| {
            let mut h = [0u8; 64];
            h[0..4].copy_from_slice(&name.to_le_bytes());
            h[24..32].copy_from_slice(&offset.to_le_bytes());
            h[32..40].copy_from_slice(&size.to_le_bytes());
            h
        };
        for offset in &offsets[..sections.len()] {
            file.extend_from_slice(&header(*offset, data_offset, DESCRIPTION.len() as u64));
        }
        file.extend_from_slice(&header(
            offsets[sections.len()],
            names_offset,
            names.len() as u64,
        ));
        file
    }

    #[test]
    fn the_elf_reader_finds_exactly_one_description() {
        let (path, ()) = write(&elf_file(&[ELF_SECTION]));
        let description = read_description(&path.0).unwrap();
        assert_eq!(description.entry, "main");
        let (path, ()) = write(&elf_file(&[]));
        assert!(read_description(&path.0).is_err());
        let (path, ()) = write(&elf_file(&[ELF_SECTION, ELF_SECTION]));
        assert!(read_description(&path.0).is_err());
    }

    #[test]
    fn other_files_are_refused() {
        for bytes in [&b"#!/bin/sh\n"[..], b"\xca\xfe\xba\xbe\0\0\0\x02", b"\x7f"] {
            let (path, ()) = write(bytes);
            assert!(read_description(&path.0).is_err());
        }
    }
}
