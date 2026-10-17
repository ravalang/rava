//! Language profiles (Design 112, WP06 and WP07 notes): language 0.0.2 adds
//! the Environment and Secret effects as bits 8 and 9; 0.0.1 keeps exactly
//! eight.
use rava_compiler::standard::StandardContext;
use rava_core::{EFFECT_NAMES, KNOWN_EFFECT_BITS, LanguageProfile};
use rava_source::{SourceLimit, SourceStore};

fn compile(
    text: &str,
    profile: LanguageProfile,
) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
    let source = SourceStore::default()
        .add("profile.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile_with_context(&source, &StandardContext::capture().with_profile(profile))
}

const BOTH: &str = "domain App\ndef configure() ret Int requires [Environment, Secret] =\n  return 1\ndef main() ret Int =\n  return 2\n";

#[test]
fn profiles_name_their_effects_in_bit_order() {
    assert_eq!(LanguageProfile::default(), LanguageProfile::V0_1);
    assert_eq!(LanguageProfile::V0_1.effect_names(), &EFFECT_NAMES[..8]);
    assert_eq!(
        &LanguageProfile::V0_2.effect_names()[8..],
        &["Environment", "Secret"]
    );
    assert_eq!(LanguageProfile::V0_1.effect_mask(), 0xff);
    assert_eq!(LanguageProfile::V0_2.effect_mask(), 0x3ff);
    assert_eq!(KNOWN_EFFECT_BITS, 0x3ff);
    assert_eq!(
        (
            LanguageProfile::V0_1.name(),
            LanguageProfile::V0_2.name(),
            LanguageProfile::V0_3.name()
        ),
        ("rava-0.0.1", "rava-0.0.2", "rava-0.0.3")
    );
    assert_eq!(LanguageProfile::CURRENT, LanguageProfile::V0_3);
    // Manifests name the semantic version; `0.1` is 0.0.1's earlier spelling.
    for (text, profile) in [
        ("0.0.1", Some(LanguageProfile::V0_1)),
        ("0.1", Some(LanguageProfile::V0_1)),
        ("0.0.2", Some(LanguageProfile::V0_2)),
        ("0.0.3", Some(LanguageProfile::V0_3)),
        ("0.2", None),
        ("0.0.4", None),
    ] {
        assert_eq!(LanguageProfile::from_language(text), profile, "{text}");
    }
    assert_eq!(
        (
            LanguageProfile::V0_1.language(),
            LanguageProfile::V0_2.language()
        ),
        ("0.0.1", "0.0.2")
    );
}

#[test]
fn language_0_2_checks_and_verifies_environment_and_secret() {
    let program = compile(BOTH, LanguageProfile::V0_2).unwrap();
    assert_eq!(program.profile(), LanguageProfile::V0_2);
    let configure = program
        .functions()
        .iter()
        .find(|function| function.name == "configure")
        .unwrap();
    assert_eq!(configure.effects, (1 << 8) | (1 << 9));
}

#[test]
fn language_0_1_refuses_the_new_effects_and_offers_only_its_own() {
    let error = compile(BOTH, LanguageProfile::V0_1).unwrap_err();
    let diagnostic = &error.diagnostics[0];
    assert_eq!(diagnostic.code, "E_EFFECT");
    assert_eq!(
        &*diagnostic.message,
        "`Environment` is an effect of language 0.0.2."
    );
    let note = diagnostic.notes.join("\n");
    assert!(
        note.contains("`Task`") && !note.contains("`Secret`"),
        "{note}"
    );
    // An ordinary 0.1 program is unchanged and records its profile.
    let program = compile(
        "domain App\ndef main() ret Int requires [Clock] =\n  return 1\n",
        LanguageProfile::V0_1,
    )
    .unwrap();
    assert_eq!(program.profile(), LanguageProfile::V0_1);
}

#[test]
fn the_core_refuses_profile_bits_a_program_was_not_verified_for() {
    let program = compile(BOTH, LanguageProfile::V0_2).unwrap();
    // Without a profile the core verifies under 0.1, which has no bit 8 or 9.
    let error = rava_core::verify_with_data(
        program.functions().to_vec(),
        program.records().to_vec(),
        program.variants().to_vec(),
    )
    .unwrap_err();
    assert!(
        format!("{error:?}").contains("UnknownEffectBit"),
        "{error:?}"
    );
}
