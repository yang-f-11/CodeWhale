//! Dual-Plan Auto MVP — plan enhancement pipeline.
//!
//! dual-plan is a plan *enhancer*, not an executor. The pipeline stages
//! (router → primary + secondary → judge → finalizer) only produce structured
//! planning text. Real execution power stays with CodeWhale's existing plan
//! executor: the `AppMode::Plan` turn loop in `core::engine`.
//!
//! Stage 3 added the serde schemas and prompt templates. Stage 4 added the
//! configuration (`[dual_plan]` table) and the rule-based router. Stage 5 adds
//! the pipeline (primary + secondary → judge → finalizer, dry-run). The plan
//! adapter and `/dual-plan` command wiring land in later stages and will be
//! added to this module then.

// The schemas, prompts, config, router, and pipeline defined here are not yet
// wired into the runtime (command/executor stages come later). Suppress
// dead-code warnings for the whole module until the later stages consume these
// items; remove this attribute once the pipeline is invoked from a command.
#![allow(dead_code)]

pub mod config;
pub mod pipeline;
pub mod prompts;
pub mod router;
pub mod schemas;
