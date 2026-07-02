//! Dual-Plan Auto MVP — plan enhancement pipeline.
//!
//! dual-plan is a plan *enhancer*, not an executor. The pipeline stages
//! (router → primary + secondary → judge → finalizer) only produce structured
//! planning text. Real execution power stays with CodeWhale's existing plan
//! executor: the `AppMode::Plan` turn loop in `core::engine`.
//!
//! Stage 3 added the serde schemas and prompt templates. Stage 4 adds the
//! configuration (`[dual_plan]` table) and the rule-based router. The pipeline
//! (LLM calls), plan adapter, and `/dual-plan` command wiring land in later
//! stages and will be added to this module then.

// The schemas, prompts, config, and router defined here are not yet wired into
// the runtime (pipeline/command/executor stages come later). Suppress dead-code
// warnings for the whole module until the later stages consume these items;
// remove this attribute once the pipeline calls them.
#![allow(dead_code)]

pub mod config;
pub mod prompts;
pub mod router;
pub mod schemas;
