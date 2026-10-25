use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-format-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rava"))
        .args(args)
        .output()
        .unwrap()
}

fn path(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn stdout_check_and_atomic_write_have_distinct_behaviour() {
    let fixture = Fixture::new();
    let source = fixture.file(
        "path with spaces.rava",
        "def main( ) ret Int =\r\n    return 1+2\r\n",
    );
    let original = fs::read(&source).unwrap();

    let stdout = run(&["format", path(&source), "--stdout"]);
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(stdout.stdout, b"def main() ret Int =\n  return 1 + 2\n");
    assert_eq!(fs::read(&source).unwrap(), original);

    let check = run(&["format", path(&source), "--check", "--json"]);
    assert_eq!(check.status.code(), Some(1));
    let check_json: serde_json::Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(check_json["profile"], "M07-01-format");
    assert_eq!(check_json["changed"], true);
    assert_eq!(check_json["success"], false);
    assert_eq!(
        check_json["diagnostics"][0]["explanation"]["reason"],
        "tools.format_required"
    );
    assert!(
        check_json["diagnostics"][0]["labels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(fs::read(&source).unwrap(), original);

    let write = run(&["format", path(&source), "--json"]);
    assert!(
        write.status.success(),
        "{}",
        String::from_utf8_lossy(&write.stderr)
    );
    let write_json: serde_json::Value = serde_json::from_slice(&write.stdout).unwrap();
    assert_eq!(write_json["changed"], true);
    assert_eq!(
        fs::read(&source).unwrap(),
        b"def main() ret Int =\n  return 1 + 2\n"
    );
    assert!(run(&["format", path(&source), "--check"]).status.success());

    let leftovers = fs::read_dir(&fixture.0)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains(".rava-format-")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn json_stdout_embeds_formatted_text_without_mutating_input() {
    let fixture = Fixture::new();
    let source = fixture.file("main.rava", "def main( ) ret Int =\n    return 42\n");
    let before = fs::read(&source).unwrap();
    let output = run(&["format", path(&source), "--stdout", "--json"]);
    assert!(output.status.success());
    let data: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(data["success"], true);
    assert_eq!(data["changed"], true);
    assert_eq!(data["text"], "def main() ret Int =\n  return 42\n");
    assert_eq!(fs::read(&source).unwrap(), before);
}

#[test]
fn stdout_keeps_possessive_type_application_and_unary_sign_spacing() {
    let fixture = Fixture::new();
    let canonical = "type Sale has
  region of String
  and amount of Int

def summarize(group of Group of (String, Sale)) ret Int =
  let total be from group's items as sale
    then calculate sum of sale's amount
  return total

def sum leaves(in tree of Tree of (Int)) ret Int =
  when tree
    is -1 then
      return -1
    is anything then
      return call sum leaves(in: tree) - 1
";
    let source = fixture.file("spacing.rava", canonical);
    let output = run(&["format", path(&source), "--stdout"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, canonical.as_bytes());
    assert!(run(&["format", path(&source), "--check"]).status.success());

    let loose = fixture.file(
        "loose.rava",
        "type Sale has
  region of String
  and amount of Int

def summarize(group of Group of(String, Sale)) ret Int =
  let total be from group'sitems as sale
    then calculate sum of sale'samount
  return total

def sum leaves (in tree of Tree of(Int)) ret Int =
  when tree
    is - 1 then
      return - 1
    is anything then
      return call sum leaves (in: tree)-1
",
    );
    let output = run(&["format", path(&loose), "--stdout"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, canonical.as_bytes());
}

#[test]
fn stdout_breaks_wide_jsx_opening_tags_one_attribute_per_line() {
    let fixture = Fixture::new();
    let source = fixture.file(
        "cards.rava",
        concat!(
            "type CardProperties has\n",
            "  title of String\n",
            "\n",
            "public def card(properties of CardProperties, children of List of Ui) ret Ui =\n",
            "  let title be properties.title\n",
            "  let content be call ui fragment(children: children)\n",
            "  return jsx\"\"\"<section class=\"report-card\" title=\"${title}\" ",
            "data-kind=\"quarterly-report\" aria-label=\"Quarterly report\">",
            "<h2>${title}</h2>${content}</section>\"\"\"\n",
            "\n",
            "def main() ret String =\n",
            "  let heading be \"Your quarterly revenue report\"\n",
            "  let view be jsx\"\"\"<Card title=\"${heading}\"><p class=\"lead\" title=\"${heading}\" ",
            "id=\"quarterly-report-summary\" data-track=\"report-summary-opened\">",
            "Ready for review.</p></Card>\"\"\"\n",
            "  return call render ui(value: view)\n",
        ),
    );
    let canonical = concat!(
        "type CardProperties has\n",
        "  title of String\n",
        "\n",
        "public def card(properties of CardProperties, children of List of Ui) ret Ui =\n",
        "  let title be properties.title\n",
        "  let content be call ui fragment(children: children)\n",
        "  return jsx\"\"\"\n",
        "    <section\n",
        "      class=\"report-card\"\n",
        "      title=\"${title}\"\n",
        "      data-kind=\"quarterly-report\"\n",
        "      aria-label=\"Quarterly report\"\n",
        "    >\n",
        "      <h2>${title}</h2>\n",
        "      ${content}\n",
        "    </section>\n",
        "  \"\"\"\n",
        "\n",
        "def main() ret String =\n",
        "  let heading be \"Your quarterly revenue report\"\n",
        "  let view be jsx\"\"\"\n",
        "    <Card title=\"${heading}\">\n",
        "      <p\n",
        "        class=\"lead\"\n",
        "        title=\"${heading}\"\n",
        "        id=\"quarterly-report-summary\"\n",
        "        data-track=\"report-summary-opened\"\n",
        "      >Ready for review.</p>\n",
        "    </Card>\n",
        "  \"\"\"\n",
        "  return call render ui(value: view)\n",
    );

    let output = run(&["format", path(&source), "--stdout"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), canonical);

    let formatted = fixture.file("formatted.rava", canonical);
    assert!(
        run(&["format", path(&formatted), "--check"])
            .status
            .success()
    );
    let before = run(&["reference", path(&source)]);
    let after = run(&["reference", path(&formatted)]);
    assert!(
        before.status.success(),
        "{}",
        String::from_utf8_lossy(&before.stderr)
    );
    assert!(
        after.status.success(),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );
    assert_eq!(before.stdout, after.stdout);
    assert!(
        String::from_utf8_lossy(&after.stdout)
            .contains("data-track=\"report-summary-opened\">Ready for review.</p></section>")
    );
}

#[test]
fn invalid_source_is_rejected_without_mutation() {
    let fixture = Fixture::new();
    let source = fixture.file("bad.rava", "def main( ret Int =\n  return 42\n");
    let before = fs::read(&source).unwrap();
    let output = run(&["format", path(&source), "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let data: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(data["diagnostics"][0]["code"], "E_PARSE");
    assert_eq!(fs::read(&source).unwrap(), before);
}

#[test]
fn final_layout_limit_refuses_to_overwrite_valid_source() {
    let fixture = Fixture::new();
    let mut text = String::from(
        "type Tree with any T is either\n  Leaf with T\n  or Branch with Pair of (Tree of (T)) and (Tree of (T))\ndef main() ret Int =\n",
    );
    // Enough lines that the source is within the token limit and its laid-out form is not.
    for i in 0..3400 {
        text.push_str(&format!("  let t{i} as Tree of (Int) be Branch with ((Branch with ((Leaf with 57), (Branch with ((Leaf with -38), (Leaf with 34))))), (Leaf with 52))\n"));
    }
    text.push_str("  return 42\n");
    let source = fixture.file("trees.rava", &text);
    assert!(run(&["check", path(&source)]).status.success());
    let output = run(&["format", path(&source), "--json"]);
    assert!(!output.status.success());
    let data: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(data["diagnostics"][0]["code"], "E_FORMAT");
    assert_eq!(data["diagnostics"][0]["labels"][0]["line"], 1);
    assert_eq!(fs::read_to_string(&source).unwrap(), text);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
}

#[test]
fn generated_layout_failure_identifies_the_original_package_module() {
    let fixture = Fixture::new();
    let manifest = fixture.file("rava.toml", "[project]\nname='format'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='app.rava'\nModel='model.rava'\n");
    let app_text = "domain App\ndef main( ) ret Int =\n    return 42\n";
    let app = fixture.file("app.rava", app_text);
    let mut text = String::from("domain Model\ndef values() ret Int =\n");
    for i in 0..5 {
        text.push_str(&format!("  let a{i} be [{}]\n", vec!["1"; 14000].join(",")));
    }
    text.push_str("  return 42\n");
    let source = fixture.file("model.rava", &text);
    let output = run(&["format", "--manifest", path(&manifest), "--json"]);
    assert!(!output.status.success());
    let data: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let diagnostic = &data["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E_FORMAT");
    assert!(
        diagnostic["source"]
            .as_str()
            .unwrap()
            .ends_with("/model.rava")
    );
    assert_eq!(diagnostic["labels"][0]["line"], 1);
    assert_eq!(fs::read_to_string(&source).unwrap(), text);
    assert_eq!(fs::read_to_string(&app).unwrap(), app_text);
}

#[test]
fn manifest_format_checks_and_formats_all_mapped_modules() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rava.toml"),
        "[project]\nname='format'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n",
    )
    .unwrap();
    let model = fixture.file(
        "model.rava",
        "domain Model\npublic def value( ) ret Int =\n    return 40+2\n",
    );
    let app = fixture.file(
        "app.rava",
        "domain App\nimport Model as M\ndef main( ) ret Int =\n    return call M.value( )\n",
    );
    let manifest = fixture.0.join("rava.toml");

    let check = run(&["format", "--manifest", path(&manifest), "--check", "--json"]);
    assert_eq!(check.status.code(), Some(1));
    let data: serde_json::Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(data["modules"], 2);
    assert_eq!(data["changed"].as_array().unwrap().len(), 2);

    let formatted = run(&["format", "--manifest", path(&manifest), "--json"]);
    assert!(
        formatted.status.success(),
        "{}",
        String::from_utf8_lossy(&formatted.stderr)
    );
    assert_eq!(
        fs::read_to_string(&model).unwrap(),
        "domain Model\npublic def value() ret Int =\n  return 40 + 2\n"
    );
    assert_eq!(
        fs::read_to_string(&app).unwrap(),
        "domain App\nimport Model as M\ndef main() ret Int =\n  return call M.value()\n"
    );
    assert!(
        run(&["format", "--manifest", path(&manifest), "--check"])
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn formatter_preserves_unix_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let source = fixture.file("mode.rava", "def main( ) ret Int =\n    return 42\n");
    fs::set_permissions(&source, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(run(&["format", path(&source)]).status.success());
    assert_eq!(
        fs::metadata(&source).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[test]
fn stdin_formatter_uses_unsaved_buffer_and_never_reads_filepath() {
    let fixture = Fixture::new();
    let path_on_disk = fixture.file("buffer.rava", "def main() ret Int =\n  return 999\n");
    let before = fs::read(&path_on_disk).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rava"))
        .args(["format", "--stdin-filepath", path(&path_on_disk)])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"def main( ) ret Int =\r\n    return 40+2\r\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"def main() ret Int =\n  return 40 + 2\n");
    assert_eq!(fs::read(&path_on_disk).unwrap(), before);

    let missing = fixture.0.join("does-not-exist.rava");
    let mut child = Command::new(env!("CARGO_BIN_EXE_rava"))
        .args(["format", "--stdin-filepath", path(&missing)])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"def main() ret Int =\n  return 7\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"def main() ret Int =\n  return 7\n");
    assert!(!missing.exists());
}

#[cfg(unix)]
#[test]
fn in_place_rejects_links_and_stdout_preserves_them() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let fixture = Fixture::new();
    let text = "def main( ) ret Int =\n    return 42\n";
    let source = fixture.file("target.rava", text);
    let link = fixture.0.join("link.rava");
    symlink(&source, &link).unwrap();
    let result = run(&["format", path(&link), "--json"]);
    assert!(!result.status.success());
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&source).unwrap(), text);
    assert!(run(&["format", path(&link), "--stdout"]).status.success());
    let hard = fixture.0.join("hard.rava");
    fs::hard_link(&source, &hard).unwrap();
    assert!(!run(&["format", path(&hard)]).status.success());
    assert_eq!(
        fs::metadata(&hard).unwrap().ino(),
        fs::metadata(&source).unwrap().ino()
    );
    assert_eq!(fs::metadata(&source).unwrap().nlink(), 2);
    assert_eq!(fs::read_to_string(&source).unwrap(), text);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 3);
    let canonical = "def main() ret Int =\n  return 42\n";
    fs::write(&source, canonical).unwrap();
    for target in [&link, &hard] {
        let result = run(&["format", path(target), "--json"]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("E_IO"));
        assert!(run(&["format", path(target), "--check"]).status.success());
    }
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&source).unwrap(), canonical);
    assert_eq!(fs::metadata(&source).unwrap().nlink(), 2);
}

#[cfg(target_os = "macos")]
#[test]
fn formatter_preserves_macos_acl_and_extended_attributes() {
    let fixture = Fixture::new();
    let source = fixture.file("metadata.rava", "def main( ) ret Int =\n    return 42\n");
    let who = Command::new("/usr/bin/id").arg("-un").output().unwrap();
    assert!(who.status.success());
    let acl = format!(
        "user:{} allow read",
        String::from_utf8(who.stdout).unwrap().trim()
    );
    assert!(
        Command::new("/bin/chmod")
            .args(["+a", &acl])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("/usr/bin/xattr")
            .args(["-w", "com.rava.review", "retained"])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let read_acl = || {
        let result = Command::new("/bin/ls")
            .arg("-le")
            .arg(&source)
            .output()
            .unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let before = read_acl();
    assert!(!before.is_empty());
    let result = run(&["format", path(&source)]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(read_acl(), before);
    let attribute = Command::new("/usr/bin/xattr")
        .args(["-p", "com.rava.review"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(attribute.status.success());
    assert_eq!(attribute.stdout, b"retained\n");
}
