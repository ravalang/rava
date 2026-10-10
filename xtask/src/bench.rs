//! Development-only timing of the shared compiler phases.
use crate::TaskResult;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use std::{hint::black_box, path::Path, time::Instant};

pub fn validate(phase: &str, iterations: usize) -> TaskResult {
    if !matches!(phase, "parse" | "check" | "emit") {
        return Err("phase must be parse, check, or emit".into());
    }
    if !(1..=1000).contains(&iterations) {
        return Err("iterations must be in 1..=1000".into());
    }
    Ok(())
}

fn measure(phase: &str, source: &SourceSnapshot, iterations: usize) -> TaskResult<u128> {
    validate(phase, iterations)?;
    // Input preparation and result destruction are outside each phase timer.
    let prepared = if phase == "emit" {
        Some(rava_compiler::compile(source).map_err(|e| format!("{e:?}"))?)
    } else {
        None
    };
    let mut elapsed = 0;
    for _ in 0..iterations {
        match phase {
            "parse" => {
                let start = Instant::now();
                let result = black_box(rava_syntax::parse(black_box(source)));
                elapsed += start.elapsed().as_nanos();
                black_box(result.map_err(|e| format!("{e:?}"))?);
            }
            "check" => {
                let parsed = rava_syntax::parse_complete(source).map_err(|e| format!("{e:?}"))?;
                let start = Instant::now();
                let result = black_box(rava_compiler::compile_parsed(black_box(source), parsed));
                elapsed += start.elapsed().as_nanos();
                black_box(result.map_err(|e| format!("{e:?}"))?);
            }
            "emit" => {
                let program = prepared.as_ref().ok_or("missing verified input")?;
                let start = Instant::now();
                let result = black_box(rava_codegen::emit(black_box(program)));
                elapsed += start.elapsed().as_nanos();
                black_box(result?);
            }
            _ => unreachable!("phase was validated"),
        }
    }
    Ok(elapsed)
}

pub fn run(phase: &str, path: &Path, iterations: usize) -> TaskResult {
    validate(phase, iterations)?;
    let mut sources = SourceStore::default();
    let source = sources.add(
        path.display().to_string(),
        &std::fs::read(path)?,
        SourceLimit::default(),
    )?;
    let elapsed_ns = measure(phase, &source, iterations)?;
    println!(
        "{}",
        serde_json::json!({"phase": phase, "iterations": iterations, "elapsed_ns": elapsed_ns})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(text: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("benchmark.rava", text.as_bytes(), SourceLimit::default())
            .unwrap()
    }

    #[test]
    fn compiler_boundaries_have_distinct_failures() {
        let invalid_type = source("def main() ret Int =\n  return true\n");
        assert!(measure("parse", &invalid_type, 1).unwrap() > 0);
        assert!(measure("check", &invalid_type, 1).is_err());
        assert!(measure("emit", &invalid_type, 1).is_err());
        let invalid_syntax = source("def main(\n");
        assert!(measure("parse", &invalid_syntax, 1).is_err());
    }

    #[test]
    fn all_phases_use_valid_source_and_bounded_batches() {
        let valid = source("def main() ret Int =\n  return 42\n");
        for phase in ["parse", "check", "emit"] {
            assert!(measure(phase, &valid, 2).unwrap() > 0);
            assert!(measure(phase, &valid, 0).is_err());
            assert!(measure(phase, &valid, 1001).is_err());
        }
        assert!(measure("unknown", &valid, 1).is_err());
    }
}
