//! Dual-Plan Auto MVP — plan enhancement pipeline.
//!
//! dual-plan is a plan *enhancer*, not an executor. The pipeline stages
//! (router → primary + secondary → judge → finalizer) only produce structured
//! planning text. Real execution power stays with CodeWhale's existing plan
//! executor: the `AppMode::Plan` turn loop in `core::engine`.
//!
//! Stage 3 (this revision) ships only the serde schemas and the prompt
//! templates. Wiring (config, router logic, pipeline, plan adapter, command
//! registration) lands in later stages and will be added to this module then.

// The schemas and prompts defined here are not yet wired into the runtime
// (router/pipeline/command stages come later). Suppress dead-code warnings for
// the whole module until the later stages consume these items; remove this
// attribute once the pipeline calls them.
#![allow(dead_code)]

pub mod prompts;
pub mod schemas;
