//! Session ONNX Runtime economique en memoire.
use std::path::Path;

use ort::execution_providers::CPUExecutionProvider;
use ort::session::{builder::GraphOptimizationLevel, Session};

pub fn session(chemin: &Path) -> Result<Session, String> {
    let e = |x: ort::Error| format!("onnxruntime : {x}");
    let niveau = match std::env::var("VOIX_ORT_OPT").as_deref() {
        Ok("0") => GraphOptimizationLevel::Disable,
        Ok("1") => GraphOptimizationLevel::Level1,
        Ok("2") => GraphOptimizationLevel::Level2,
        _ => GraphOptimizationLevel::Level3,
    };
    let arene = std::env::var("VOIX_ORT_ARENE").map(|v| v == "1").unwrap_or(false);
    let mut b = Session::builder()
        .map_err(e)?
        .with_optimization_level(niveau)
        .map_err(e)?
        .with_intra_threads(2)
        .map_err(e)?
        .with_inter_threads(1)
        .map_err(e)?
        .with_memory_pattern(false)
        .map_err(e)?
        .with_intra_op_spinning(false)
        .map_err(e)?;
    if !arene {
        b = b
            .with_execution_providers([CPUExecutionProvider::default().with_arena_allocator(false).build()])
            .map_err(e)?;
    }
    b.commit_from_file(chemin).map_err(e)
}
