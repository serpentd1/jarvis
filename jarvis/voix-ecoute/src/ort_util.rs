//! Creation des sessions ONNX Runtime (CPU, peu de memoire).
use ort::execution_providers::CPUExecutionProvider;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use std::path::Path;

pub fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Session CPU : pas d'attente active des fils, pas de planification memoire, arene reglable.
pub fn session(chemin: &Path, threads: usize, arene: bool) -> Result<Session, String> {
    if !chemin.is_file() {
        return Err(format!("modele introuvable : {}", chemin.display()));
    }
    Session::builder()
        .map_err(err)?
        .with_execution_providers([CPUExecutionProvider::default().with_arena_allocator(arene).build()])
        .map_err(err)?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(err)?
        .with_intra_threads(threads.max(1))
        .map_err(err)?
        .with_inter_threads(1)
        .map_err(err)?
        .with_memory_pattern(false)
        .map_err(err)?
        .with_config_entry("session.intra_op.allow_spinning", "0")
        .map_err(err)?
        .commit_from_file(chemin)
        .map_err(|e| format!("{} : {}", chemin.display(), e))
}
