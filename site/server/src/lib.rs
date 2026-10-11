//! The server of the Rava site: it serves the exported pages, answers search and version
//! requests, offers the cookie choice, and records its own usage. No other party receives any of it.

pub mod app;
pub mod consent;
pub mod forget;
pub mod geo;
pub mod report;
pub mod search;
pub mod site;
pub mod usage;
