//! `mm-plugin-manager` — Phase 3 manager, sections, native moves, packs.
//!
//! Runs many plugins per power. Ends with two loadable packs:
//! `core` alone, `core` plus `heelo`. Direct calls serve hot paths
//! after the resolver picks the order.

#![forbid(unsafe_code)]

pub mod coordinator;
pub mod leases;
pub mod manager;
pub mod packs;

pub use coordinator::SectionCoordinator;
pub use leases::LeaseTracker;
pub use manager::{ActiveBindings, LiveBinding, Manager, ManagerError, SessionSet, SIX_FACE_TOOLS};
pub use packs::{core_pack, heelo_pack, vfs_pack};
