//! Dual-Plan Auto MVP — plan enhancement pipeline.
//!
//! dual-plan is a plan *enhancer*, not an executor. The pipeline stages
//! (router → primary + secondary → judge → finalizer) only produce structured
//! planning text. Real execution power stays with CodeWhale's existing plan
//! executor: the `AppMode::Plan` turn loop in `core::engine`.
//!
//! Stage 3 added the serde schemas and prompt templates. Stage 4 added the
//! configuration (`[dual_plan]` table) and the rule-based router. Stage 5 added
//! the pipeline (primary + secondary → judge → finalizer). Stage 6 added the
//! `/dual-plan` command. Stage 7 adds the plan adapter (`FinalExecutionPlan` →
//! `UpdatePlanArgs`), pending-plan state, and user-confirmed injection into the
//! existing plan executor (`AppMode::Plan`).

// Most dual-plan items are now wired into the runtime (command, pipeline,
// adapter). A few helpers may still be unused depending on feature flags, so
// keep the module-level allow until the surface fully settles.
#![allow(dead_code)]

pub mod config;
pub mod pipeline;
pub mod plan_adapter;
pub mod prompts;
pub mod router;
pub mod schemas;
