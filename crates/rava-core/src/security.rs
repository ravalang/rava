//! Closed contracts for the verified Rava.Security source (Design 64 sections
//! 1 and 2; Design 112, WP07 increments 6 and 7). The seven encoded values are
//! carriers holding their exact bytes; the host admits each before the
//! runtime publishes it. The three grants are carriers indexing launch
//! grants, and the four secret resources are closed types holding a handle.
use crate::resources::Operation;
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const DIGEST_ROLE: u8 = 41;
pub const AUTHENTICATOR_ROLE: u8 = 42;
pub const VERIFICATION_KEY_ROLE: u8 = 43;
pub const SIGNATURE_ROLE: u8 = 44;
pub const SEALED_BYTES_ROLE: u8 = 45;
pub const PASSWORD_RECORD_ROLE: u8 = 46;
pub const IDENTIFIER_ROLE: u8 = 47;
/// The grants are carriers holding the index of a launch grant, as
/// `EnvironmentGrant` does.
pub const ENTROPY_GRANT_ROLE: u8 = 48;
pub const SECRET_GRANT_ROLE: u8 = 49;
pub const SECRET_EXPORT_GRANT_ROLE: u8 = 50;

/// The Random effect's bit.
pub const RANDOM_EFFECT: u16 = 1 << 4;
/// The Secret effect's bit (Design 112: bit 9, language 0.0.2).
pub const SECRET_EFFECT: u16 = 1 << 9;

/// `Outcome<value, SecurityIssue>` of a Rava.Security value.
macro_rules! checked {
    ($value:literal) => {
        concat!(
            "Outcome<Rava.Security.",
            $value,
            ",Rava.Security.SecurityIssue>"
        )
    };
}

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "digest bytes",
        code: 158,
        parameters: &[("from", "Bytes")],
        result: checked!("Digest"),
        effects: 0,
    },
    Operation {
        name: "read digest",
        code: 159,
        parameters: &[("from", "Bytes")],
        result: checked!("Digest"),
        effects: 0,
    },
    Operation {
        name: "digest content",
        code: 160,
        parameters: &[("value", "Rava.Security.Digest")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "read verification key",
        code: 161,
        parameters: &[("from", "Bytes")],
        result: checked!("VerificationKey"),
        effects: 0,
    },
    Operation {
        name: "verification key bytes",
        code: 162,
        parameters: &[("value", "Rava.Security.VerificationKey")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "read signature",
        code: 163,
        parameters: &[("from", "Bytes")],
        result: checked!("Signature"),
        effects: 0,
    },
    Operation {
        name: "signature bytes",
        code: 164,
        parameters: &[("value", "Rava.Security.Signature")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "verify signature",
        code: 165,
        parameters: &[
            ("value", "Rava.Security.Signature"),
            ("for", "Bytes"),
            ("context", "Bytes"),
            ("using", "Rava.Security.VerificationKey"),
        ],
        result: "Outcome<Bool,Rava.Security.SecurityIssue>",
        effects: 0,
    },
    Operation {
        name: "read authenticator",
        code: 166,
        parameters: &[("from", "Bytes")],
        result: checked!("Authenticator"),
        effects: 0,
    },
    Operation {
        name: "authenticator bytes",
        code: 167,
        parameters: &[("value", "Rava.Security.Authenticator")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "read sealed bytes",
        code: 168,
        parameters: &[("from", "Bytes")],
        result: checked!("SealedBytes"),
        effects: 0,
    },
    Operation {
        name: "sealed bytes",
        code: 169,
        parameters: &[("value", "Rava.Security.SealedBytes")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "read password record",
        code: 170,
        parameters: &[("from", "Bytes")],
        result: checked!("PasswordRecord"),
        effects: 0,
    },
    Operation {
        name: "password record bytes",
        code: 171,
        parameters: &[("value", "Rava.Security.PasswordRecord")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "identifier bytes",
        code: 172,
        parameters: &[("value", "Rava.Security.Identifier")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "read identifier",
        code: 173,
        parameters: &[("from", "Bytes")],
        result: checked!("Identifier"),
        effects: 0,
    },
    Operation {
        name: "secure bytes",
        code: 174,
        parameters: &[("count", "Nat"), ("using", "Rava.Security.EntropyGrant")],
        result: "Outcome<Bytes,Rava.Security.EntropyIssue>",
        effects: RANDOM_EFFECT,
    },
    Operation {
        name: "new identifier",
        code: 175,
        parameters: &[("using", "Rava.Security.EntropyGrant")],
        result: "Outcome<Rava.Security.Identifier,Rava.Security.EntropyIssue>",
        effects: RANDOM_EFFECT,
    },
    Operation {
        name: "protect bytes",
        code: 176,
        parameters: &[("value", "Bytes"), ("using", "Rava.Security.SecretGrant")],
        result: "Outcome<Rava.Security.Secret,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "open secret",
        code: 177,
        parameters: &[("named", "String"), ("using", "Rava.Security.SecretGrant")],
        result: "Outcome<Rava.Security.Secret,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "open encryption key",
        code: 178,
        parameters: &[("named", "String"), ("using", "Rava.Security.SecretGrant")],
        result: "Outcome<Rava.Security.EncryptionKey,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "open authentication key",
        code: 179,
        parameters: &[("named", "String"), ("using", "Rava.Security.SecretGrant")],
        result: "Outcome<Rava.Security.AuthenticationKey,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "open signing key",
        code: 180,
        parameters: &[("named", "String"), ("using", "Rava.Security.SecretGrant")],
        result: "Outcome<Rava.Security.SigningKey,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "new encryption key",
        code: 181,
        parameters: &[
            ("using", "Rava.Security.SecretGrant"),
            ("entropy", "Rava.Security.EntropyGrant"),
        ],
        result: "Outcome<Rava.Security.EncryptionKey,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT | RANDOM_EFFECT,
    },
    Operation {
        name: "new authentication key",
        code: 182,
        parameters: &[
            ("using", "Rava.Security.SecretGrant"),
            ("entropy", "Rava.Security.EntropyGrant"),
        ],
        result: "Outcome<Rava.Security.AuthenticationKey,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT | RANDOM_EFFECT,
    },
    Operation {
        name: "new signing key",
        code: 183,
        parameters: &[
            ("using", "Rava.Security.SecretGrant"),
            ("entropy", "Rava.Security.EntropyGrant"),
        ],
        result: "Outcome<Rava.Security.SigningKey,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT | RANDOM_EFFECT,
    },
    Operation {
        name: "verification key",
        code: 184,
        parameters: &[("for", "Rava.Security.SigningKey")],
        result: "Outcome<Rava.Security.VerificationKey,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "authenticate bytes",
        code: 185,
        parameters: &[
            ("content", "Bytes"),
            ("context", "Bytes"),
            ("using", "Rava.Security.AuthenticationKey"),
        ],
        result: "Outcome<Rava.Security.Authenticator,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "verify authenticator",
        code: 186,
        parameters: &[
            ("value", "Rava.Security.Authenticator"),
            ("for", "Bytes"),
            ("context", "Bytes"),
            ("using", "Rava.Security.AuthenticationKey"),
        ],
        result: "Outcome<Bool,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "sign bytes",
        code: 187,
        parameters: &[
            ("content", "Bytes"),
            ("context", "Bytes"),
            ("using", "Rava.Security.SigningKey"),
        ],
        result: "Outcome<Rava.Security.Signature,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "seal bytes",
        code: 188,
        parameters: &[
            ("content", "Bytes"),
            ("context", "Bytes"),
            ("using", "Rava.Security.EncryptionKey"),
            ("entropy", "Rava.Security.EntropyGrant"),
        ],
        result: "Outcome<Rava.Security.SealedBytes,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT | RANDOM_EFFECT,
    },
    Operation {
        name: "open bytes",
        code: 189,
        parameters: &[
            ("from", "Rava.Security.SealedBytes"),
            ("context", "Bytes"),
            ("using", "Rava.Security.EncryptionKey"),
        ],
        result: "Outcome<Bytes,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "password record",
        code: 190,
        parameters: &[
            ("for", "Rava.Security.Secret"),
            ("entropy", "Rava.Security.EntropyGrant"),
        ],
        result: "Outcome<Rava.Security.PasswordRecord,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT | RANDOM_EFFECT,
    },
    Operation {
        name: "verify password",
        code: 191,
        parameters: &[
            ("value", "Rava.Security.Secret"),
            ("against", "Rava.Security.PasswordRecord"),
        ],
        result: "Outcome<Bool,Rava.Security.SecurityIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "export secret",
        code: 192,
        parameters: &[
            ("value", "Rava.Security.Secret"),
            ("using", "Rava.Security.SecretExportGrant"),
        ],
        result: "Outcome<Bytes,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "export encryption key",
        code: 193,
        parameters: &[
            ("value", "Rava.Security.EncryptionKey"),
            ("using", "Rava.Security.SecretExportGrant"),
        ],
        result: "Outcome<Bytes,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "export authentication key",
        code: 194,
        parameters: &[
            ("value", "Rava.Security.AuthenticationKey"),
            ("using", "Rava.Security.SecretExportGrant"),
        ],
        result: "Outcome<Bytes,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "export signing key",
        code: 195,
        parameters: &[
            ("value", "Rava.Security.SigningKey"),
            ("using", "Rava.Security.SecretExportGrant"),
        ],
        result: "Outcome<Bytes,Rava.Security.SecretIssue>",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "destroy secret",
        code: 196,
        parameters: &[("value", "Rava.Security.Secret")],
        result: "Unit",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "destroy encryption key",
        code: 197,
        parameters: &[("value", "Rava.Security.EncryptionKey")],
        result: "Unit",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "destroy authentication key",
        code: 198,
        parameters: &[("value", "Rava.Security.AuthenticationKey")],
        result: "Unit",
        effects: SECRET_EFFECT,
    },
    Operation {
        name: "destroy signing key",
        code: 199,
        parameters: &[("value", "Rava.Security.SigningKey")],
        result: "Unit",
        effects: SECRET_EFFECT,
    },
];

pub fn validate_operation<S: crate::resources::Schema>(
    schema: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    let operation = OPERATIONS
        .iter()
        .find(|operation| operation.code == code)
        .ok_or_else(|| err(V::UnknownCollectionOperation))?;
    crate::standard::validate_operation_patterns(schema, operation, args, out)
}
