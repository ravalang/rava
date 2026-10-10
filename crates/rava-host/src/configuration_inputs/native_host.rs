//! Exact OS and ABI observations for the selected native target.
use super::{LoadError, check_limit, native_plan::BoundNativePlan};
use rava_source::configuration::{
    ConfigurationError, ConfigurationErrorKind, MAX_CONFIGURATION_BYTES, TargetImage,
};
use std::mem::size_of;

/// Fresh platform comparison bound to one admitted invocation plan.
#[derive(Debug)]
pub struct ObservedNativeHost<'a> {
    plan: &'a BoundNativePlan<'a>,
}
impl<'a> ObservedNativeHost<'a> {
    pub fn observe(
        plan: &'a BoundNativePlan<'a>,
        remaining_metadata: usize,
    ) -> Result<Self, LoadError> {
        check_limit(
            "native host metadata bytes",
            remaining_metadata.min(MAX_CONFIGURATION_BYTES),
            size_of::<Self>() + os::SCRATCH_BYTES,
        )?;
        check(plan)?;
        Ok(Self { plan })
    }
    pub fn plan(&self) -> &BoundNativePlan<'_> {
        self.plan
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>()
    }
    pub fn revalidate(&self, remaining_metadata: usize) -> Result<(), LoadError> {
        check_limit(
            "native host metadata bytes",
            remaining_metadata.min(MAX_CONFIGURATION_BYTES),
            os::SCRATCH_BYTES,
        )?;
        check(self.plan)
    }
}
fn check(plan: &BoundNativePlan<'_>) -> Result<(), LoadError> {
    let configuration = plan.configuration();
    let image = configuration
        .catalog()
        .target_image(&configuration.record().toolchain.target_image)
        .expect("admitted selected target image");
    os::visit(|field, value| compare(image, field, value))
}

#[derive(Clone, Copy, Debug)]
enum Field {
    Target,
    Architecture,
    OsName,
    OsVersion,
    OsBuild,
    AbiFamily,
    AbiVersion,
}
impl Field {
    fn key(self) -> &'static str {
        match self {
            Self::Target => "native host target",
            Self::Architecture => "native host architecture",
            Self::OsName => "native host OS",
            Self::OsVersion => "native host OS version",
            Self::OsBuild => "native host OS build",
            Self::AbiFamily => "native host ABI",
            Self::AbiVersion => "native host ABI version",
        }
    }
    fn expected(self, image: &TargetImage) -> &str {
        match self {
            Self::Target => &image.target,
            Self::Architecture => &image.architecture,
            Self::OsName => &image.os.name,
            Self::OsVersion => &image.os.version,
            Self::OsBuild => &image.os.build,
            Self::AbiFamily => &image.abi.family,
            Self::AbiVersion => &image.abi.version,
        }
    }
}
fn failure(kind: ConfigurationErrorKind, field: &'static str, detail: &'static str) -> LoadError {
    LoadError::Configuration(ConfigurationError {
        kind,
        field,
        detail,
        limit: None,
    })
}
fn compare(image: &TargetImage, field: Field, value: &str) -> Result<(), LoadError> {
    if field.expected(image) != value {
        return Err(failure(
            ConfigurationErrorKind::Identity,
            field.key(),
            "the running host differs from the selected target image",
        ));
    }
    Ok(())
}
fn architecture(machine: &str) -> Result<&'static str, LoadError> {
    match machine {
        "arm64" | "aarch64" => Ok("aarch64"),
        _ => Err(failure(
            ConfigurationErrorKind::Unsupported,
            "native host architecture",
            "the running architecture has no selected native execution profile",
        )),
    }
}
const MAX_FACT_BYTES: usize = 4096;
fn text(bytes: &[u8]) -> Result<&str, LoadError> {
    let Some((&0, value)) = bytes.split_last() else {
        return Err(LoadError::Invalid("native host fields require a final NUL"));
    };
    check_limit("native host field bytes", MAX_FACT_BYTES, value.len())?;
    if value.is_empty() || value.contains(&0) {
        return Err(LoadError::Invalid(
            "native host fields require nonempty text without embedded NUL",
        ));
    }
    std::str::from_utf8(value).map_err(|_| LoadError::Invalid("native host fields require UTF-8"))
}

/// `kern.osversion`, the build of the running macOS; shared cache files are
/// trusted by UUID only under the build they were hashed under.
pub(super) fn os_build() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut buffer = [0u8; MAX_FACT_BYTES + 1];
        os::sysctl(c"kern.osversion", &mut buffer)
            .ok()
            .map(str::to_owned)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Bounded OS boundary. uname writes a fully initialized fixed record; sysctl
/// writes only its supplied buffer. GNU libc returns an immutable static C string.
mod os {
    #![allow(unsafe_code)]
    use super::*;
    use std::io;
    pub(super) const SCRATCH_BYTES: usize = size_of::<libc::utsname>() + MAX_FACT_BYTES + 1;

    pub(super) fn uname_text(value: &[libc::c_char]) -> Result<&str, LoadError> {
        let length = value
            .iter()
            .position(|&v| v == 0)
            .ok_or(LoadError::Invalid("native uname field is unterminated"))?;
        // c_char has byte size; the borrowed initialized array bounds the slice.
        text(unsafe { std::slice::from_raw_parts(value.as_ptr().cast::<u8>(), length + 1) })
    }
    #[cfg(target_os = "macos")]
    pub(super) fn sysctl<'a>(
        name: &std::ffi::CStr,
        buffer: &'a mut [u8; MAX_FACT_BYTES + 1],
    ) -> Result<&'a str, LoadError> {
        let mut length = buffer.len();
        // The kernel receives a valid NUL-terminated name and the exact writable
        // buffer extent. No input value or owning pointer crosses this boundary.
        if unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        } != 0
        {
            return Err(LoadError::Io(io::Error::last_os_error()));
        }
        let bytes = buffer.get(..length).ok_or(LoadError::Invalid(
            "native sysctl length exceeds its supplied buffer",
        ))?;
        text(bytes)
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn glibc() -> Result<&'static str, LoadError> {
        // libc documents a process-static, immutable NUL-terminated string.
        // Inspect only through its terminator, up to the admitted field ceiling.
        let pointer = unsafe { libc::gnu_get_libc_version() };
        if pointer.is_null() {
            return Err(LoadError::Invalid("native GNU ABI version is unavailable"));
        }
        for length in 0..=MAX_FACT_BYTES {
            if unsafe { pointer.add(length).read() } == 0 {
                return text(unsafe {
                    std::slice::from_raw_parts(pointer.cast::<u8>(), length + 1)
                });
            }
        }
        Err(super::super::limit(
            "native host field bytes",
            MAX_FACT_BYTES,
            MAX_FACT_BYTES + 1,
        ))
    }
    pub(super) fn visit(
        mut consume: impl FnMut(Field, &str) -> Result<(), LoadError>,
    ) -> Result<(), LoadError> {
        let mut name: libc::utsname = unsafe { std::mem::zeroed() };
        if unsafe { libc::uname(&mut name) } != 0 {
            return Err(LoadError::Io(io::Error::last_os_error()));
        }
        consume(
            Field::Architecture,
            architecture(uname_text(&name.machine)?)?,
        )?;
        #[cfg(target_os = "macos")]
        {
            consume(Field::Target, "aarch64-apple-darwin")?;
            consume(Field::OsName, "macos")?;
            consume(Field::AbiFamily, "darwin")?;
            let mut buffer = [0u8; MAX_FACT_BYTES + 1];
            for (field, key) in [
                (Field::OsVersion, c"kern.osproductversion"),
                (Field::OsBuild, c"kern.osversion"),
                (Field::AbiVersion, c"kern.osrelease"),
            ] {
                consume(field, sysctl(key, &mut buffer)?)?;
            }
            Ok(())
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            consume(Field::Target, "aarch64-unknown-linux-gnu")?;
            consume(Field::OsName, "linux")?;
            consume(Field::AbiFamily, "gnu")?;
            consume(Field::OsVersion, uname_text(&name.release)?)?;
            consume(Field::OsBuild, uname_text(&name.version)?)?;
            consume(Field::AbiVersion, glibc()?)?;
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
        {
            Err(failure(
                ConfigurationErrorKind::Unsupported,
                "native host platform",
                "the running platform has no selected native execution profile",
            ))
        }
    }
}

#[cfg(test)]
#[path = "native_host/tests.rs"]
pub(super) mod tests;
