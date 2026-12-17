//! ink-wasm：把核心暴露给前端（wasm）或原生宿主（Tauri）。

pub mod engine;
pub use engine::{Engine, Tool};

#[cfg(target_arch = "wasm32")]
mod wasm_bind;

#[cfg(target_arch = "wasm32")]
pub use wasm_bind::App;