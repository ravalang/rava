//! Write borrowed request data directly into the bounded request body.
use super::decisions::{DecisionEvidence, DecisionImage, DecisionQuestion};
use std::io::{self, Write};

fn string(out: &mut impl Write, value: &str) -> io::Result<()> {
    serde_json::to_writer(out, value).map_err(io::Error::other)
}
fn picture(out: &mut impl Write, image: &DecisionImage) -> io::Result<()> {
    out.write_all(b"{\"type\":\"input_image\",\"image_url\":\"data:")?;
    out.write_all(image.media_type().as_bytes())?;
    out.write_all(b";base64,")?;
    {
        let mut encoder = base64::write::EncoderWriter::new(
            &mut *out,
            &base64::engine::general_purpose::STANDARD,
        );
        encoder.write_all(image.encoded())?;
        encoder.finish()?;
    }
    out.write_all(b"\"}")
}
fn words(out: &mut impl Write, text: &str) -> io::Result<()> {
    out.write_all(b"{\"type\":\"input_text\",\"text\":")?;
    string(out, text)?;
    out.write_all(b"}")
}
pub(super) fn write_request(
    out: &mut impl Write,
    model: &str,
    questions: &[DecisionQuestion],
    evidence: &[DecisionEvidence],
) -> io::Result<()> {
    out.write_all(b"{\"model\":")?;
    string(out, model)?;
    out.write_all(b",\"input\":")?;
    if evidence.is_empty() {
        out.write_all(b"\"\"")?;
    } else {
        out.write_all(b"[{\"role\":\"user\",\"content\":[")?;
        for (index, item) in evidence.iter().enumerate() {
            if index != 0 {
                out.write_all(b",")?;
            }
            match item {
                DecisionEvidence::Words(text) => words(out, text)?,
                DecisionEvidence::Picture(image) => picture(out, image)?,
                // prepare_decisions validated this text without allocating a JSON tree.
                DecisionEvidence::Data(text) => {
                    out.write_all(b"{\"type\":\"input_json\",\"data\":")?;
                    out.write_all(text.as_bytes())?;
                    out.write_all(b"}")?;
                }
            }
        }
        out.write_all(b"]}]")?;
    }
    out.write_all(b",\"questions\":[")?;
    for (index, question) in questions.iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        let (kind, name, ask, image, entries) = match question {
            DecisionQuestion::Predicate { name, ask, image } => {
                ("predicate", name, ask, image, None)
            }
            DecisionQuestion::Choice {
                name,
                ask,
                image,
                choices,
            } => (
                "choice",
                name,
                ask,
                image,
                Some(("choices", "value", choices)),
            ),
            DecisionQuestion::Score {
                name,
                ask,
                image,
                levels,
            } => ("score", name, ask, image, Some(("levels", "label", levels))),
        };
        out.write_all(b"{\"type\":")?;
        string(out, kind)?;
        out.write_all(b",\"name\":")?;
        string(out, name)?;
        out.write_all(b",\"instructions\":")?;
        if let Some(image) = image {
            out.write_all(b"[")?;
            words(out, ask)?;
            out.write_all(b",")?;
            picture(out, image)?;
            out.write_all(b"]")?;
        } else {
            string(out, ask)?;
        }
        if let Some((field, key, entries)) = entries {
            out.write_all(b",")?;
            string(out, field)?;
            out.write_all(b":[")?;
            for (index, (value, meaning)) in entries.iter().enumerate() {
                if index != 0 {
                    out.write_all(b",")?;
                }
                out.write_all(b"{")?;
                string(out, key)?;
                out.write_all(b":")?;
                string(out, value)?;
                out.write_all(b",\"description\":")?;
                string(out, meaning)?;
                out.write_all(b"}")?;
            }
            out.write_all(b"]")?;
        }
        out.write_all(b"}")?;
    }
    out.write_all(b"]}")
}
