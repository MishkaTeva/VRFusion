//! Standard-library-only entry point matching the Control Center's sibling
//! telemetry modules. Compile directly with rustc --test, no egui or SteamVR.
#![allow(dead_code)]
#[path = "../vrfusion_ui/src/depth_quality.rs"]
mod depth_quality;
#[path = "../vrfusion_ui/src/fbt_submission.rs"]
mod fbt_submission;
#[path = "../vrfusion_ui/src/sole_reference.rs"]
mod sole_reference;
#[path = "../vrfusion_ui/src/telemetry.rs"]
mod telemetry;
