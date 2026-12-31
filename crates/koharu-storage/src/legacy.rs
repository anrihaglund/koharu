//! Reader for the 0.83-era `.khrproj` folder: `blobs/` sharded files plus two
//! alternating `state-*.khr` snapshots. Kept solely for the single-file
//! converter; new projects never write this layout.

use std::{fs, path::Path};

use revision::revisioned;
use serde::{Deserialize, Serialize};

use crate::{BlobId, DocumentId, Error, Result, Revision};

const MAGIC: &[u8; 8] = b"KHRSTATE";
const VERSION: u32 = 1;
const HEADER_BYTES: usize = 8 + 4 + 8 + 32;
const MAX_STATE_BYTES: usize = 512 * 1024 * 1024;

#[revisioned(revision = 1)]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct StoredState {
    pub document: DocumentId,
    pub revision: Revision,
    pub blobs: Vec<BlobId>,
    pub payload: Vec<u8>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum Slot {
    A,
    B,
}

impl Slot {
    fn filename(self) -> &'static str {
        match self {
            Self::A => "state-a.khr",
            Self::B => "state-b.khr",
        }
    }
}

pub(crate) fn path(root: &Path, slot: Slot) -> std::path::PathBuf {
    root.join(slot.filename())
}

pub(crate) fn load(root: &Path, slot: Slot) -> Result<Option<StoredState>> {
    let path = path(root, slot);
    if !path.try_exists()? {
        return Ok(None);
    }
    let bytes = fs::read(path)?;
    decode(&bytes).map(Some)
}

fn decode(encoded: &[u8]) -> Result<StoredState> {
    if encoded.len() < HEADER_BYTES || &encoded[..8] != MAGIC {
        return Err(Error::NotAProject);
    }
    let version = u32::from_le_bytes(encoded[8..12].try_into().expect("fixed header range"));
    if version != VERSION {
        return Err(Error::UnsupportedFormat(version));
    }
    let body_len = u64::from_le_bytes(encoded[12..20].try_into().expect("fixed header range"));
    let body_len = usize::try_from(body_len)
        .map_err(|_| Error::invalid("state length does not fit this platform"))?;
    if body_len > MAX_STATE_BYTES || encoded.len() != HEADER_BYTES + body_len {
        return Err(Error::invalid("state length is invalid"));
    }
    let expected = &encoded[20..52];
    let body = &encoded[HEADER_BYTES..];
    if blake3::hash(body).as_bytes() != expected {
        return Err(Error::invalid("state checksum mismatch"));
    }
    let state: StoredState = revision::from_slice(body)?;
    validate(&state)?;
    Ok(state)
}

fn validate(state: &StoredState) -> Result<()> {
    if state.payload.len() > MAX_STATE_BYTES {
        return Err(Error::invalid("scene payload exceeds the maximum size"));
    }
    if state.blobs.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Error::invalid("state blob IDs are not sorted and unique"));
    }
    Ok(())
}

/// Reads one legacy blob file's bytes.
pub(crate) fn read_blob(root: &Path, id: BlobId) -> Result<Vec<u8>> {
    let name = id.to_string();
    let path = root.join("blobs").join(&name[..2]).join(name);
    fs::read(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => Error::BlobNotFound(id),
        _ => Error::Io(error),
    })
}
