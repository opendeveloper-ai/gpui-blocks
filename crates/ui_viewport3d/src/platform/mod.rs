//! Native zero-copy integration plans.
//!
//! These modules deliberately expose status and synchronization contracts,
//! not fabricated working adapters. A platform bridge must remain unavailable
//! until its native import, lifetime, fence, and device-loss paths are tested.

pub mod linux;
pub mod macos;
pub mod windows;

/// State of a platform interop adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeInteropStatus {
    /// Architecture and contract documented; no native importer is selected.
    ScaffoldOnly,
    /// Native importer compiled but not yet certified on a real driver.
    ImplementedUnverified,
    /// Native importer passed resource, synchronization, resize, and teardown tests.
    Certified,
}

/// Static description of a platform's native shared-texture protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeInteropPlan {
    pub platform: &'static str,
    pub resource: &'static str,
    pub import_path: &'static str,
    pub producer_to_consumer_sync: &'static str,
    pub consumer_to_producer_sync: &'static str,
    pub unsafe_invariants: &'static [&'static str],
}

/// Native adapter readiness summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeInteropAvailability {
    pub status: NativeInteropStatus,
    pub plan: NativeInteropPlan,
}

#[cfg(test)]
mod tests {
    use super::{NativeInteropStatus, linux, macos, windows};

    #[test]
    fn native_adapters_are_not_marked_ready_before_platform_validation() {
        assert_eq!(
            macos::availability().status,
            NativeInteropStatus::ScaffoldOnly
        );
        assert_eq!(
            windows::availability().status,
            NativeInteropStatus::ScaffoldOnly
        );
        assert_eq!(
            linux::availability().status,
            NativeInteropStatus::ScaffoldOnly
        );
    }
}
