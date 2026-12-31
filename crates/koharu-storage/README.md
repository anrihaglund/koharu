# koharu-storage

`koharu-storage` owns one project format: a single `.khr` SQLite container
holding the latest complete opaque state plus immutable content-addressed blobs.
It is document persistence, not version control. Undo, redo, scene semantics,
rendering, and autosave policy belong above this crate.

## Format

A project is one file whose first 16 bytes are the standard SQLite header. The
file's `application_id` is `0x4B484652` ("KHFR"), deliberately different from
upstream's "KHRU" so the two applications never open each other's files. It
holds four `STRICT` tables:

- `project`: singleton row with the container version and the document ID.
- `state`: singleton row with the revision, the opaque payload, and the
  referenced-blob list.
- `blobs`: `hash` primary key and `bytes`, `WITHOUT ROWID`. The hash is the
  BLAKE3 hash of the exact bytes, so reusing an ID performs no write.
- `meta`: key/value settings that live outside the scene and its undo history
  (for example the colour well's recent colours). It is created with
  `CREATE TABLE IF NOT EXISTS` on open, so older files gain it.

The default rollback journal is used (no WAL). While a project is open a
`<name>.khr-journal` sits beside it and disappears on close, so a closed project
is exactly one file.

Legacy `.khrproj` folders (two alternating `state-*.khr` slots plus sharded
blob files) are read only by `legacy.rs`. Opening one converts it to a `.khr`
file and renames the folder to `<name>.khrproj.backup`. Nothing writes the old
layout. The conversion takes the newest snapshot whose blobs are all present,
and fails, leaving the folder, if there is none or a blob cannot be read. It
writes `<name>.khr.converting` and renames it into place; a `.khr` without a
state beside its folder is redone.

## Ownership

`Session` owns the project path, the exclusive database handle, the serialized
publisher, and the current durable head. Clones share those owners.

`State` is one immutable opaque payload and its complete `Blobs` scope. `Blobs`
owns both reachability and byte lifetimes: live states hold `Weak` leases on the
blobs they read, so garbage collection cannot remove a blob that can still be
read. Blob bytes are read only through the blob API (`read_blob(BlobId)`); no
file paths leave the crate.

`koharu-scene` owns payload encoding, entity invariants, referenced-blob
enumeration, and in-memory undo. The application owns dirty state and autosave
scheduling.

## Exclusivity

Opening sets `locking_mode=EXCLUSIVE` and runs `BEGIN EXCLUSIVE; COMMIT;` right
after connecting, with a zero busy timeout. A second opener gets `SQLITE_BUSY`,
reported as `Error::Locked`; `open` retries for two seconds at 100 ms intervals
so a predecessor process can finish releasing the file. The lock lasts as long
as any blob handle or loaded state exists. No sidecar lock file is used;
opening deletes a stale `.khr.lock` left by older builds.

## Public API

The public API passes one complete state:

```rust,ignore
let session = Session::open(path).await?;
let current = session.load().await?;

let image = Bytes::from(encoded_image);
let image_id = BlobId::for_bytes(&image);
let next = current.update(
    current.revision().next().unwrap(),
    encoded_scene,
    referenced_blob_ids,
    [(image_id, image)],
)?;

let durable = session.save(&next).await?;
let bytes = durable.blobs().get(image_id).await?;
session.collect_garbage().await?;
```

`State::update` derives a new complete state from an existing one. It retains
still-referenced pending bytes, validates newly available bytes against their
IDs, and rejects bytes that the state does not reference.

A crash during a write leaves that journal holding the pages to restore, and
SQLite finds it by name. Anything that moves, copies or deletes a closed
project calls `settle` first, or it parts the file from its journal.

## Publication

Only one save per open project publishes at a time. Cancelling a save or a
collection does not interrupt it: the blocking task keeps the writer lock until
it finishes, and a save advances the durable head there. A save validates document
ownership, requires a revision newer than the durable head, and then writes the
missing blobs and the state in one SQLite transaction. The in-memory durable
head advances only after the transaction commits, so a failed save leaves the
previous state loadable.

All blocking database work runs on Tokio blocking workers.

## Garbage collection

Collection is explicit (`collect_garbage`), keeps every blob referenced by the
stored state or leased by a live `Blobs` scope (including scene undo history),
and deletes the rest in its own transaction. It never runs inside a save.

A save only ever adds blobs, and every edit that replaces an image leaves the
old one behind, so a project that is never collected grows without bound.
Deleting rows does not shrink a SQLite file (`auto_vacuum` is off), so after
deleting, collection runs `VACUUM` when at least 1 MiB of free pages has piled
up. `VACUUM` rewrites the file and needs temporary disk space of up to the
file's size. Callers collect when a project opens (no undo history yet, so
everything unreferenced is garbage) and when it closes (after dropping the
history that was leasing superseded blobs).

While a project stays open, `collect_garbage_in_place` deletes the same blobs
without the `VACUUM`: SQLite hands the emptied pages to the next saves, so the
file stops growing without a pause of rewriting it. The scene session calls it
after cutting back its undo history. `Blobs` scopes register their lease when
they are created and drop the entries of dead leases at the same time.

## Required verification

Focused tests cover save/reopen and large blobs, rejecting a file that is not a
project, a missing blob, lock lifetime and retry, garbage collection, stale-save
rejection, legacy folder conversion, the single-file guarantee, and project
settings in `meta`. State payloads above 512 MiB are refused. Tests that corrupt
blobs or reopen a project must drop every `Session` and blob handle first,
because those handles hold the database lock.
