//! Exact selected-driver policy; expanded operands retain their typed inventories.
use super::*;

fn literal(argument: Option<&Argument>, expected: &str) -> bool {
    matches!(argument, Some(Argument::Literal(value)) if value == expected)
}
fn count(arguments: &[Argument], expected: &str) -> usize {
    arguments
        .iter()
        .filter(|a| literal(Some(a), expected))
        .count()
}
fn selector<'a>(arguments: &'a [Argument], option: &str) -> Option<(usize, &'a str)> {
    let mut found = None;
    for (index, argument) in arguments.iter().enumerate() {
        if literal(Some(argument), option) {
            if found.is_some() {
                return None;
            }
            let Argument::Literal(value) = arguments.get(index + 1)? else {
                return None;
            };
            found = Some((index, value.as_str()));
        }
    }
    found
}
fn version(value: &str) -> bool {
    let mut count = 0;
    for part in value.split('.') {
        count += 1;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    count <= 3
}
fn search(argument: &Argument) -> bool {
    matches!(argument, Argument::InventoryDirectory(v) | Argument::PrefixedDirectory{directory:v,..}
        if matches!(v.role, DirectoryRole::LibrarySearch | DirectoryRole::FrameworkSearch))
}
fn searches<'a>(
    arguments: impl Iterator<Item = &'a Argument>,
    image: &TargetImage,
    frameworks: bool,
) -> bool {
    let expected = [
        ("-L", "usr/lib", DirectoryRole::LibrarySearch),
        ("-L", "usr/local/lib", DirectoryRole::LibrarySearch),
        ("-F", "Library/Frameworks", DirectoryRole::FrameworkSearch),
        (
            "-F",
            "System/Library/Frameworks",
            DirectoryRole::FrameworkSearch,
        ),
    ];
    let mut at = 0;
    for argument in arguments {
        let Some((prefix, path, role)) = expected.get(at) else {
            return false;
        };
        if !matches!(argument,Argument::PrefixedDirectory{prefix:p,directory:d}
            if p == prefix && d.inventory == image.sysroot && d.path == *path && d.role == *role)
        {
            return false;
        }
        at += 1;
    }
    at == if frameworks { 4 } else { 2 }
}

pub(super) fn configured(
    s: &ProfileSettings,
    row: &CatalogRow,
    image: &TargetImage,
) -> Result<(), ConfigurationError> {
    use Argument::Slot;
    use PathSlot::*;
    let target = if row.target == "aarch64-apple-darwin" {
        "--target=aarch64-apple-darwin"
    } else {
        "--target=aarch64-unknown-linux-gnu"
    };
    let prefix = [
        "--no-default-config",
        target,
        "-Wno-override-module",
        "-O0",
        "-x",
        "ir",
        "-c",
    ];
    let c = &s.compile.arguments;
    require(
        s.compile.tool == "cc"
            && c.len() == 10
            && c.iter()
                .take(7)
                .zip(prefix)
                .all(|(a, v)| literal(Some(a), v))
            && matches!(c[7], Slot(Source))
            && literal(c.get(8), "-o")
            && matches!(c[9], Slot(Object)),
        "compile",
        "configured compile selects its target and suppresses implicit driver configuration",
    )?;
    let l = &s.link.arguments;
    require(
        s.link.tool == "cc"
            && l.len() >= 6
            && literal(l.first(), "--no-default-config")
            && literal(l.get(1), target)
            && matches!(l[2], Slot(Object))
            && matches!(l[3], Slot(Runtime))
            && literal(l.get(4), "-o")
            && matches!(l[5], Slot(Output)),
        "link",
        "configured link selects its target and exact private input/output slots",
    )?;
    if row.target == "aarch64-apple-darwin" {
        let frameworks = s.driver_commands[1].commands.iter().flat_map(|c| &c.arguments)
            .any(|a| matches!(a,Argument::Literal(v) if matches!(v.as_str(),"-framework"|"-weak_framework"|"-reexport_framework")));
        require(
            l.len() >= 8
                && literal(l.get(6), "-liconv")
                && literal(l.get(7), "-Wl,-Z")
                && searches(l[8..].iter(), image, frameworks),
            "link",
            "macOS link retains ordered selected-SDK searches with implicit roots disabled",
        )?;
    } else {
        let suffix = ["-ldl", "-lpthread", "-lm", "-lrt", "-lutil"];
        let linker = &s.driver_commands[1].commands[0].executable;
        require(
            l.len() == 13
                && l[6..11]
                    .iter()
                    .zip(suffix)
                    .all(|(a, v)| literal(Some(a), v))
                && matches!(l.get(11),Some(Argument::PrefixedPath{prefix,inventory,path})
                    if prefix == "--ld-path=" && inventory == &linker.inventory && path == &linker.path)
                && literal(l.get(12), "-Wl,-nostdlib"),
            "link",
            "Linux link retains its library requests, selected linker and disabled implicit searches",
        )?;
    }
    Ok(())
}

pub(super) fn expanded(
    s: &ProfileSettings,
    row: &CatalogRow,
    image: &TargetImage,
) -> Result<(), ConfigurationError> {
    require(
        s.driver_commands
            .iter()
            .all(|stage| stage.commands.len() == 1),
        "driver_commands",
        "selected driver retains one compile and one link command",
    )?;
    let compile = &s.driver_commands[0].commands[0].arguments;
    let link = &s.driver_commands[1].commands[0].arguments;
    let triple = selector(compile, "-triple").map(|(_, value)| value);
    let selected = if row.target == "aarch64-apple-darwin" {
        triple
            .and_then(|v| v.strip_prefix("arm64-apple-macosx"))
            .is_some_and(version)
    } else {
        triple == Some("aarch64-unknown-linux-gnu")
    };
    require(
        count(compile, "-cc1") == 1 && selected,
        "driver target",
        "expanded compiler has one compatible selected target",
    )?;
    if row.target == "aarch64-apple-darwin" {
        let platform = selector(link, "-platform_version");
        let selected = platform.is_some_and(|(i, v)| {
            v == "macos"
                && [2, 3].iter().all(
                    |offset| matches!(link.get(i+offset),Some(Argument::Literal(v)) if version(v)),
                )
        });
        require(
            selector(link, "-arch").map(|(_, v)| v) == Some("arm64")
                && selected
                && count(link, "-Z") == 1,
            "driver target",
            "expanded macOS link retains its architecture, platform and disabled implicit search roots",
        )?;
        let frameworks = link.iter().any(|a|matches!(a,Argument::Literal(v) if matches!(v.as_str(),"-framework"|"-weak_framework"|"-reexport_framework")));
        require(
            searches(link.iter().filter(|a| search(a)), image, frameworks),
            "link search",
            "expanded macOS link searches match the configured ordered SDK roots",
        )?;
    } else {
        require(
            selector(link, "-m").map(|(_, v)| v) == Some("aarch64linux")
                && count(link, "-nostdlib") == 1,
            "driver target",
            "expanded Linux link selects aarch64 with implicit search directories disabled",
        )?;
        require(
            link.iter().any(search)
                && link.iter().filter(|a| search(a)).all(|a| {
                    matches!(a,
                    Argument::InventoryDirectory(v) | Argument::PrefixedDirectory{directory:v,..}
                    if v.role == DirectoryRole::LibrarySearch)
                })
                && !link.iter().any(|a| {
                    matches!(a,Argument::Literal(v)
                    if matches!(v.as_str(),"-framework"|"-weak_framework"|"-reexport_framework"))
                }),
            "link search",
            "expanded Linux link retains explicit library searches without framework operands",
        )?;
    }
    Ok(())
}
