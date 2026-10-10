//! Qualification-only complete catalog admission through existing public APIs.
use rava_host::configuration_inputs::{self, HostSelection};
use rava_source::configuration::{
    BuildProfile, CatalogAllowance, CompilerIdentity, ConfigurationSelection,
    MAX_CONFIGURATION_BYTES,
};
use std::{fmt::Write, path::PathBuf};

const SOURCE: &str = env!("P03_SOURCE_COMMIT");
const FIXED: usize = 64 * 1024;
const ROWS: [(&str, BuildProfile); 2] = [
    ("aarch64-apple-darwin", BuildProfile::Development),
    ("aarch64-apple-darwin", BuildProfile::Release),
];

fn require(value: bool, detail: &str) -> Result<(), String> {
    if value { Ok(()) } else { Err(detail.into()) }
}

fn remaining(used: usize) -> Result<usize, String> {
    MAX_CONFIGURATION_BYTES.checked_sub(used).ok_or_else(|| "readback metadata allowance exceeded".into())
}

fn readback(filename: PathBuf) -> Result<String, String> {
    require(filename.is_absolute() && filename.as_os_str().len() <= 16_384,
            "readback requires one bounded absolute host-selection path")?;
    require(SOURCE.len() == 40 && SOURCE.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "readback requires its exact compiled source commit")?;
    let compiler = CompilerIdentity {
        release_version: rava_stdlib::TOOLCHAIN_VERSION,
        language_profile: rava_stdlib::LANGUAGE_PROFILE,
        compiler: rava_stdlib::COMPILER_DIGEST,
        core_catalog: rava_stdlib::CORE_CATALOG_DIGEST,
        private_bridge: rava_stdlib::BRIDGE_DIGEST,
        standard_bundle: rava_stdlib::BUNDLE_DIGEST,
    };
    // Receipt text is bounded ASCII: these values are compiled constants, exact
    // admitted targets/profiles and typed hexadecimal digests, never filenames.
    require([compiler.release_version, compiler.language_profile, rava_stdlib::TARGET]
        .iter().all(|s| s.len() <= 4096 && s.bytes().all(|b| (0x20..=0x7e).contains(&b)
                                                       && b != b'"' && b != b'\\')),
        "compiled receipt text needs JSON-safe ASCII")?;
    let selected = HostSelection::load(&filename, remaining(FIXED)?)
        .map_err(|e| format!("selection: {e:?}"))?;
    require(selected.target() == rava_stdlib::TARGET, "selection target differs from this compiled host")?;
    let mut retained = FIXED.checked_add(selected.metadata_bytes()).ok_or("readback metadata overflow")?;
    let bindings = selected.load_bindings(remaining(retained)?)
        .map_err(|e| format!("bindings: {e:?}"))?;
    retained = retained.checked_add(bindings.metadata_bytes()).ok_or("readback metadata overflow")?;
    let configuration_allowance = remaining(retained)?;
    let catalog = configuration_inputs::load(selected.catalog_file(), bindings.object_locations(),
        selected.approval(), compiler, CatalogAllowance::default())
        .map_err(|e| format!("complete catalog admission: {e:?}"))?;
    bindings.validate_catalog(&catalog).map_err(|e| format!("complete bindings: {e:?}"))?;
    require(catalog.record().rows.len() == ROWS.len(), "readback requires exactly two macOS catalog rows")?;
    let mut configurations: [String; 2] = std::array::from_fn(|_| String::new());
    for (index, (row, (target, profile))) in catalog.record().rows.iter().zip(ROWS).enumerate() {
        require(row.target == target && row.profile == profile, "catalog row order or membership differs")?;
        let configuration = catalog.select(ConfigurationSelection {
            root_configuration: None, root_features: &[], target, profile,
        }, configuration_allowance).map_err(|e| format!("approved row {index}: {e:?}"))?;
        require(configuration.record().target == target && configuration.record().profile == profile
                && configuration.record().toolchain == row.toolchain,
                "selected Configuration differs from its admitted catalog row")?;
        configurations[index] = configuration.digest().as_str().to_owned();
    }
    // The fixed arena covers both macOS digest owners and receipt encoding.
    let mut output = String::with_capacity(16 * 1024);
    write!(&mut output, "{{\"schema\":\"rava.p03-catalog-readback\",\"version\":1,\"status\":\"passed\",\"source_commit\":\"{}\",\"host\":\"{}\",\"semantic\":{{\"release_version\":\"{}\",\"language_profile\":\"{}\",\"compiler\":\"{}\",\"core_catalog\":\"{}\",\"private_bridge\":\"{}\",\"expected_standard_bundle_digest\":\"{}\"}},\"catalog\":{{\"digest\":\"{}\",\"length\":{},\"objects\":{},\"inventory_bytes\":{},\"evidence_bytes\":{}}},\"selection\":{{\"target\":\"{}\",\"profile\":\"{}\"}},\"rows\":[",
        SOURCE, rava_stdlib::TARGET, compiler.release_version, compiler.language_profile,
        compiler.compiler, compiler.core_catalog, compiler.private_bridge, compiler.standard_bundle,
        catalog.digest().as_str(), catalog.canonical_bytes().len(), catalog.record().objects.len(),
        catalog.inventory_bytes(), catalog.evidence_bytes(), selected.target(), selected.profile().as_str())
        .map_err(|e| format!("receipt: {e}"))?;
    for (index, row) in catalog.record().rows.iter().enumerate() {
        if index > 0 { output.push(','); }
        write!(&mut output, "{{\"target\":\"{}\",\"profile\":\"{}\",\"qualification\":\"{}\",\"configuration\":\"{}\"}}",
            row.target, row.profile.as_str(), row.qualification.as_str(), configurations[index])
            .map_err(|e| format!("row receipt: {e}"))?;
    }
    output.push_str("]}\n");
    require(output.len() <= 16 * 1024, "readback receipt exceeds its fixed allowance")?;
    Ok(output)
}

fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let filename = match (arguments.next(), arguments.next()) {
        (Some(filename), None) => PathBuf::from(filename),
        _ => { eprintln!("usage: p03_catalog_readback ABSOLUTE_HOST_SELECTION"); std::process::exit(2); }
    };
    match readback(filename) {
        Ok(receipt) => print!("{receipt}"),
        Err(error) => { eprintln!("catalog readback failed: {error}"); std::process::exit(1); }
    }
}
