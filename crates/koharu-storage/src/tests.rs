use std::{fs, time::Duration};

use bytes::Bytes;

use crate::{BlobId, DocumentId, Error, Revision, Session, State};

fn session_file(root: &std::path::Path, name: &str) -> std::path::PathBuf {
    root.join(format!("{name}.khr"))
}

#[tokio::test]
async fn saves_reopens_and_reads_large_blobs() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let document = DocumentId::new();
    let session = Session::create(&file, document, Bytes::from_static(b"initial"))
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from(vec![7; 512 * 1024]);
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"updated"),
            [id],
            [(id, bytes.clone())],
        )
        .unwrap();
    let saved = session.save(&proposed).await.unwrap();
    assert_eq!(saved.blobs().get(id).await.unwrap(), bytes);
    assert!(file.is_file());
    drop((initial, proposed, saved, session));

    let reopened = Session::open(&file).await.unwrap();
    let loaded = reopened.load().await.unwrap();
    assert_eq!(loaded.document_id(), document);
    assert_eq!(loaded.revision(), Revision::new(1));
    assert_eq!(loaded.payload(), &Bytes::from_static(b"updated"));
    assert_eq!(loaded.blobs().get(id).await.unwrap(), bytes);
}

#[tokio::test]
async fn refuses_a_file_that_is_not_a_project() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("not-a-project.khr");
    fs::write(&file, b"random bytes").unwrap();
    assert!(matches!(
        Session::open(&file).await,
        Err(Error::NotAProject)
    ));
}

#[tokio::test]
async fn a_missing_blob_is_a_hard_error() {
    // The container commits state and blobs in one transaction, so a missing
    // blob means real corruption, not a recoverable torn write: opening
    // refuses rather than silently rolling the project back a revision.
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::from_static(b"initial"))
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from_static(b"blob");
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"newest"),
            [id],
            [(id, bytes)],
        )
        .unwrap();
    session.save(&proposed).await.unwrap();
    drop((initial, proposed, session));

    // Corrupt the container by deleting the blob row out from under it.
    let connection = rusqlite::Connection::open(&file).unwrap();
    connection
        .execute("DELETE FROM blobs WHERE hash = ?1", [id.to_string()])
        .unwrap();
    drop(connection);

    let error = Session::open(&file).await.unwrap_err();
    assert!(matches!(error, Error::BlobNotFound(missing) if missing == id));
}

#[tokio::test]
async fn project_lock_lives_as_long_as_blob_scopes() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let state = session.load().await.unwrap();
    drop(session);
    assert!(matches!(Session::open(&file).await, Err(Error::Locked)));
    drop(state);
    Session::open(&file).await.unwrap();
}

#[tokio::test]
async fn open_retries_until_a_lingering_lock_is_released() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    drop(session);

    // A predecessor instance that is shutting down holds the project for half
    // a second after the user is already able to click it again. The
    // handshake makes the holder lock first, deterministically.
    let held = file.clone();
    let (locked_signal, locked_signal_rx) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let connection = rusqlite::Connection::open(&held).unwrap();
        connection
            .pragma_update(None, "locking_mode", "EXCLUSIVE")
            .unwrap();
        connection
            .execute_batch("BEGIN EXCLUSIVE; COMMIT;")
            .unwrap();
        locked_signal.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        drop(connection);
    });
    locked_signal_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("holder locked the project");

    let opened = Session::open(&file).await.unwrap();
    holder.join().unwrap();
    assert_eq!(opened.revision(), Revision::ZERO);
}
#[tokio::test]
async fn garbage_collection_removes_unreferenced_blobs() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from_static(b"retained");
    let id = BlobId::for_bytes(&bytes);
    let first_proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"one"),
            [id],
            [(id, bytes)],
        )
        .unwrap();
    let first = session.save(&first_proposed).await.unwrap();
    drop(first_proposed);
    let second_proposed = first
        .update(Revision::new(2), Bytes::from_static(b"two"), [], [])
        .unwrap();
    let second = session.save(&second_proposed).await.unwrap();
    drop(second_proposed);
    // The live `first` handle still leases the blob, so nothing is collected.
    assert_eq!(session.collect_garbage().await.unwrap().blobs, 0);

    let third_proposed = second
        .update(Revision::new(3), Bytes::from_static(b"three"), [], [])
        .unwrap();
    let third = session.save(&third_proposed).await.unwrap();
    drop(third_proposed);
    drop((initial, first, second, third));
    let report = session.collect_garbage().await.unwrap();
    assert_eq!(report.blobs, 1);
}

#[tokio::test]
async fn rejects_stale_saves() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let state = session.load().await.unwrap();
    assert!(matches!(
        session.save(&state).await,
        Err(Error::RevisionConflict { .. })
    ));
}

/// Writes one state slot with the layout the legacy reader accepts.
fn write_legacy_slot(
    folder: &std::path::Path,
    slot: crate::legacy::Slot,
    document: DocumentId,
    revision: u64,
    payload: &[u8],
    blobs: Vec<BlobId>,
) {
    let body = revision::to_vec(&crate::legacy::StoredState {
        document,
        revision: Revision::new(revision),
        blobs,
        payload: payload.to_vec(),
    })
    .unwrap();
    let mut encoded = Vec::with_capacity(52 + body.len());
    encoded.extend_from_slice(b"KHRSTATE");
    encoded.extend_from_slice(&1u32.to_le_bytes());
    encoded.extend_from_slice(&(body.len() as u64).to_le_bytes());
    encoded.extend_from_slice(blake3::hash(&body).as_bytes());
    encoded.extend_from_slice(&body);
    fs::create_dir_all(folder.join("blobs")).unwrap();
    fs::write(crate::legacy::path(folder, slot), &encoded).unwrap();
}

fn write_legacy_blob(folder: &std::path::Path, bytes: &[u8]) {
    let name = BlobId::for_bytes(bytes).to_string();
    let shard = folder.join("blobs").join(&name[..2]);
    fs::create_dir_all(&shard).unwrap();
    fs::write(shard.join(name), bytes).unwrap();
}

#[tokio::test]
async fn legacy_folders_convert_to_the_single_file_container() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("legacy.khrproj");
    write_legacy_slot(
        &folder,
        crate::legacy::Slot::A,
        DocumentId::new(),
        2,
        b"legacy payload",
        Vec::new(),
    );

    // Open the folder: storage converts it in place to `legacy.khr`.
    let session = Session::open(&folder).await.unwrap();
    assert_eq!(session.revision(), Revision::new(2));
    let loaded = session.load().await.unwrap();
    assert_eq!(loaded.payload(), &Bytes::from_static(b"legacy payload"));
    assert!(session_file(root.path(), "legacy").is_file());
    assert!(folder.with_file_name("legacy.khrproj.backup").is_dir());
    drop((session, loaded));

    // Reopening uses the converted container directly.
    let reopened = Session::open(session_file(root.path(), "legacy"))
        .await
        .unwrap();
    assert_eq!(
        reopened.load().await.unwrap().payload(),
        &Bytes::from_static(b"legacy payload")
    );
}

#[tokio::test]
async fn a_project_is_a_single_file() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from_static(b"blob");
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"updated"),
            [id],
            [(id, bytes)],
        )
        .unwrap();
    let saved = session.save(&proposed).await.unwrap();
    // In exclusive locking mode SQLite keeps its rollback journal open (and
    // on disk) until the connection closes, so look once the project is closed.
    drop((initial, proposed, saved, session));
    let names = std::fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(names, vec![file.file_name().unwrap().to_owned()]);
}

#[tokio::test]
async fn project_settings_persist_in_the_file() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::from_static(b"initial"))
        .await
        .unwrap();
    assert_eq!(session.meta("recent_colors").await.unwrap(), None);
    session
        .set_meta("recent_colors", r##"["#FF0000"]"##)
        .await
        .unwrap();
    session
        .set_meta("recent_colors", r##"["#00FF00"]"##)
        .await
        .unwrap();
    drop(session);

    let reopened = Session::open(&file).await.unwrap();
    assert_eq!(
        reopened.meta("recent_colors").await.unwrap().as_deref(),
        Some(r##"["#00FF00"]"##)
    );
}

#[tokio::test]
async fn garbage_collection_gives_the_space_back_to_the_file() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let blobs = (1..=4u8)
        .map(|fill| {
            let bytes = Bytes::from(vec![fill; 600 * 1024]);
            (BlobId::for_bytes(&bytes), bytes)
        })
        .collect::<Vec<_>>();
    let all = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"all"),
            blobs.iter().map(|(id, _)| *id),
            blobs.iter().cloned(),
        )
        .unwrap();
    let first = session.save(&all).await.unwrap();
    let (kept, kept_bytes) = blobs[3].clone();
    let only_last = first
        .update(Revision::new(2), Bytes::from_static(b"last"), [kept], [])
        .unwrap();
    let second = session.save(&only_last).await.unwrap();
    // Live states lease their blobs, so release every handle before collecting.
    drop((initial, all, first, only_last, second));

    let bloated = fs::metadata(&file).unwrap().len();
    assert!(bloated > 4 * 600 * 1024);
    let report = session.collect_garbage().await.unwrap();
    assert_eq!(report.blobs, 3);
    assert_eq!(report.bytes, 3 * 600 * 1024);
    // Deleting rows alone leaves the pages in the file; compaction returns them.
    let compacted = fs::metadata(&file).unwrap().len();
    assert!(compacted < bloated / 2, "{compacted} bytes from {bloated}");
    drop(session);

    let reopened = Session::open(&file).await.unwrap();
    let loaded = reopened.load().await.unwrap();
    assert_eq!(loaded.revision(), Revision::new(2));
    assert_eq!(loaded.blobs().get(kept).await.unwrap(), kept_bytes);
}

#[tokio::test]
async fn in_place_collection_lets_the_next_saves_reuse_the_space() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let blob = |fill: u8| {
        let bytes = Bytes::from(vec![fill; 600 * 1024]);
        (BlobId::for_bytes(&bytes), bytes)
    };
    let mut state = session.load().await.unwrap();
    let mut revision = 0;
    let mut save = async |state: &State, fill: u8| {
        revision += 1;
        let (id, bytes) = blob(fill);
        let proposed = state
            .update(
                Revision::new(revision),
                Bytes::from_static(b"stroke"),
                [id],
                [(id, bytes)],
            )
            .unwrap();
        session.save(&proposed).await.unwrap()
    };
    // Each state supersedes the last, like successive brush strokes.
    for fill in 1..=4u8 {
        state = save(&state, fill).await;
    }
    let grown = fs::metadata(&file).unwrap().len();
    assert!(grown > 4 * 600 * 1024);

    // Only the head is still referenced once the older states are gone.
    let report = session.collect_garbage_in_place().await.unwrap();
    assert_eq!(report.blobs, 3);
    assert_eq!(fs::metadata(&file).unwrap().len(), grown);

    // The freed pages take the following strokes, so the file stays put.
    for fill in 5..=7u8 {
        state = save(&state, fill).await;
    }
    let after = fs::metadata(&file).unwrap().len();
    assert!(after <= grown + 256 * 1024, "{after} bytes from {grown}");
}

#[tokio::test]
async fn dead_leases_are_pruned_as_new_states_arrive() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let mut state = session.load().await.unwrap();
    for revision in 1..=50u64 {
        let bytes = Bytes::from(vec![revision as u8; 16]);
        let id = BlobId::for_bytes(&bytes);
        let proposed = state
            .update(
                Revision::new(revision),
                Bytes::from_static(b"edit"),
                [id],
                [(id, bytes)],
            )
            .unwrap();
        state = session.save(&proposed).await.unwrap();
    }
    assert!(session.lease_count() < 10, "{}", session.lease_count());
}

/// The folder format kept two slots so that a torn newest one could be skipped:
/// its opener took the highest revision whose blobs were all present.
#[tokio::test]
async fn legacy_conversion_falls_back_to_the_slot_whose_blobs_are_present() {
    use crate::legacy::Slot;

    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("torn.khrproj");
    let document = DocumentId::new();
    write_legacy_slot(&folder, Slot::A, document, 1, b"complete", Vec::new());
    let lost = BlobId::for_bytes(b"never reached the disk");
    write_legacy_slot(&folder, Slot::B, document, 2, b"torn", vec![lost]);

    let session = Session::open(&folder)
        .await
        .expect("the older, complete slot opens");
    assert_eq!(session.revision(), Revision::new(1));
    assert_eq!(
        session.load().await.unwrap().payload(),
        &Bytes::from_static(b"complete")
    );
}

/// A blob that cannot be read (missing, or held by another process) must not
/// produce a container without it, nor retire the folder that still has the
/// rest of the project.
#[tokio::test]
async fn a_failed_legacy_conversion_leaves_the_folder_to_be_retried() {
    use crate::legacy::Slot;

    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("unreadable.khrproj");
    let bytes = b"page image";
    let id = BlobId::for_bytes(bytes);
    write_legacy_slot(&folder, Slot::A, DocumentId::new(), 1, b"state", vec![id]);

    Session::open(&folder).await.unwrap_err();
    assert!(folder.is_dir(), "the folder was retired");
    assert!(
        !session_file(root.path(), "unreadable").exists(),
        "a container without the blob was left behind"
    );

    write_legacy_blob(&folder, bytes);
    let session = Session::open(&folder).await.unwrap();
    let loaded = session.load().await.unwrap();
    assert_eq!(loaded.blobs().get(id).await.unwrap().as_ref(), bytes);
}

/// A crash or a full disk after the container is created but before its state
/// is written leaves this file beside an intact folder.
#[tokio::test]
async fn an_interrupted_legacy_conversion_does_not_block_the_folder() {
    use crate::{legacy::Slot, sqlite::Database};

    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("interrupted.khrproj");
    let document = DocumentId::new();
    write_legacy_slot(&folder, Slot::A, document, 1, b"state", Vec::new());
    drop(Database::create(&session_file(root.path(), "interrupted"), document).unwrap());

    let session = Session::open(&folder)
        .await
        .expect("the conversion is redone");
    assert_eq!(
        session.load().await.unwrap().payload(),
        &Bytes::from_static(b"state")
    );
}

/// The application opens the `.khr` whenever there is one, so a half-written
/// file has to be redone from that path too.
#[tokio::test]
async fn opening_a_half_converted_file_converts_its_folder() {
    use crate::{legacy::Slot, sqlite::Database};

    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("half.khrproj");
    let file = session_file(root.path(), "half");
    let document = DocumentId::new();
    write_legacy_slot(&folder, Slot::A, document, 1, b"state", Vec::new());
    drop(Database::create(&file, document).unwrap());
    fs::write(root.path().join("half.khr.converting"), b"partial").unwrap();

    let session = Session::open(&file).await.unwrap();
    assert_eq!(session.revision(), Revision::new(1));
    assert!(folder.with_file_name("half.khrproj.backup").is_dir());
    assert!(!root.path().join("half.khr.converting").exists());
}

/// Dropping a `save` future does not stop its blocking task, which still
/// commits. The session must not then collect what that commit references.
#[tokio::test]
async fn a_cancelled_save_does_not_let_collection_delete_committed_blobs() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from_static(b"blob");
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"updated"),
            [id],
            [(id, bytes)],
        )
        .unwrap();

    {
        let mut save = std::pin::pin!(session.save(&proposed));
        let started = std::future::poll_fn(|context| {
            std::task::Poll::Ready(save.as_mut().poll(context).is_pending())
        })
        .await;
        assert!(started, "the save finished before it could be cancelled");
    }
    // Nothing observable reports when the detached task has committed.
    tokio::time::sleep(Duration::from_millis(500)).await;

    drop((initial, proposed));
    session.collect_garbage().await.unwrap();
    drop(session);

    Session::open(&file)
        .await
        .expect("the project still has the blobs its state references");
}

/// A crash during a write leaves a journal beside the file, which SQLite finds
/// by name and needs to undo the half-written pages.
#[tokio::test]
async fn a_settled_project_survives_being_moved_after_a_crash() {
    let root = tempfile::tempdir().unwrap();
    let file = session_file(root.path(), "project");
    let session = Session::create(&file, DocumentId::new(), Bytes::from_static(b"initial"))
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from(vec![7; 256 * 1024]);
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"saved"),
            [id],
            [(id, bytes.clone())],
        )
        .unwrap();
    session.save(&proposed).await.unwrap();
    drop((initial, proposed, session));

    // What the disk holds with a transaction half written.
    let crashed = session_file(root.path(), "crashed");
    let bare = session_file(root.path(), "bare");
    let connection = rusqlite::Connection::open(&file).unwrap();
    connection
        .execute_batch(
            "PRAGMA cache_size = 1;
             BEGIN EXCLUSIVE;
             UPDATE blobs SET bytes = zeroblob(length(bytes));",
        )
        .unwrap();
    fs::copy(&file, &crashed).unwrap();
    fs::copy(&file, &bare).unwrap();
    fs::copy(
        root.path().join("project.khr-journal"),
        root.path().join("crashed.khr-journal"),
    )
    .unwrap();
    drop(connection);

    // Without its journal the half-written file is damaged.
    let damaged = match Session::open(&bare).await {
        Ok(session) => {
            let state = session.load().await.unwrap();
            state.blobs().get(id).await.ok() != Some(bytes.clone())
        }
        Err(_) => true,
    };
    assert!(damaged, "the simulated crash damaged nothing");

    crate::settle(&crashed).unwrap();
    assert!(!root.path().join("crashed.khr-journal").exists());
    let moved = session_file(root.path(), "moved");
    fs::rename(&crashed, &moved).unwrap();
    let session = Session::open(&moved).await.unwrap();
    let state = session.load().await.unwrap();
    assert_eq!(state.blobs().get(id).await.unwrap(), bytes);
}
