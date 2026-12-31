//! Single-file project containers and immutable content-addressed blobs.

mod blobs;
mod error;
mod ids;
mod legacy;
mod session;
mod sqlite;

pub use blobs::Blobs;
pub use bytes::Bytes;
pub use error::{Error, Result};
pub use ids::{BlobId, DocumentId, PatchId, Revision};
pub use session::{GcReport, Session, State, settle};

#[cfg(test)]
mod tests;
