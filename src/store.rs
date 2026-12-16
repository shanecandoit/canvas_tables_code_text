//! The object store the UI commits through.
//!
//! A commit hashes the payload on the caller's thread (cheap, and the new
//! `head_sha256` is needed at once) and hands the file write to a
//! background writer thread, so a slow disk or a virus scanner never stalls
//! a frame. Recently committed and recently read objects stay in a small
//! in-memory cache: a Starlark run that starts right after a commit finds
//! its inputs even before the file has landed on disk.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use uuid::Uuid;

use crate::canonical::{Sha256Hash, content_hash};
use crate::cas::{BlockPayload, Cas, CasObject};

/// How many objects the in-memory cache keeps.
const CACHE_CAPACITY: usize = 256;

enum WriterMessage {
    Write(Box<CasObject>),
    Flush(mpsc::Sender<()>),
}

pub struct ObjectStore {
    cas: Arc<Cas>,
    writer: Option<mpsc::Sender<WriterMessage>>,
    writer_thread: Option<JoinHandle<()>>,
    cache: Mutex<RecentObjects>,
    errors: Arc<Mutex<Vec<String>>>,
}

impl ObjectStore {
    /// Open the `.objects/` store under a workspace folder.
    pub fn open(workspace: impl AsRef<Path>) -> std::io::Result<Self> {
        let cas = Arc::new(Cas::new(workspace)?);
        let errors = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = mpsc::channel::<WriterMessage>();
        let writer_cas = Arc::clone(&cas);
        let writer_errors = Arc::clone(&errors);
        let writer_thread =
            thread::Builder::new()
                .name("object-writer".into())
                .spawn(move || {
                    for message in rx {
                        match message {
                            WriterMessage::Write(object) => {
                                let sha = object.sha256.clone();
                                if let Err(error) = writer_cas.write(*object)
                                    && let Ok(mut errors) = writer_errors.lock()
                                {
                                    errors.push(format!(
                                        "could not save object {}: {error}",
                                        sha.short()
                                    ));
                                }
                            }
                            WriterMessage::Flush(done) => {
                                let _ = done.send(());
                            }
                        }
                    }
                })?;
        Ok(Self {
            cas,
            writer: Some(tx),
            writer_thread: Some(writer_thread),
            cache: Mutex::new(RecentObjects::default()),
            errors,
        })
    }

    /// The underlying store, for services that write on their own threads.
    pub fn cas(&self) -> Arc<Cas> {
        Arc::clone(&self.cas)
    }

    /// Record a new revision of block `uuid` and return its hash. The file
    /// is written in the background; committing unchanged content is a no-op.
    pub fn commit(
        &self,
        uuid: Uuid,
        parent: Option<Sha256Hash>,
        payload: BlockPayload,
    ) -> Result<Sha256Hash, String> {
        let sha256 = content_hash(&payload).map_err(|error| error.to_string())?;
        if parent.as_ref() == Some(&sha256) {
            return Ok(sha256);
        }
        let object = CasObject {
            schema_version: 1,
            uuid,
            sha256: sha256.clone(),
            parent_sha256: parent,
            kind: payload.kind(),
            created_at: chrono::Utc::now().to_rfc3339(),
            payload,
        };
        self.remember(&object);
        self.writer
            .as_ref()
            .ok_or("the object writer has stopped")?
            .send(WriterMessage::Write(Box::new(object)))
            .map_err(|_| "the object writer has stopped".to_owned())?;
        Ok(sha256)
    }

    /// Read an object, from memory when it was used recently.
    pub fn read(&self, sha256: &Sha256Hash) -> Result<CasObject, String> {
        if let Some(object) = self.cache.lock().ok().and_then(|cache| cache.get(sha256)) {
            return Ok(object);
        }
        let object = self
            .cas
            .read(sha256)
            .map_err(|error| format!("could not read object {}: {error}", sha256.short()))?;
        self.remember(&object);
        Ok(object)
    }

    /// Errors from background writes since the last call.
    pub fn take_errors(&self) -> Vec<String> {
        self.errors
            .lock()
            .map(|mut errors| std::mem::take(&mut *errors))
            .unwrap_or_default()
    }

    /// Block until every queued write is on disk.
    pub fn flush(&self) {
        let Some(writer) = &self.writer else {
            return;
        };
        let (done_tx, done_rx) = mpsc::channel();
        if writer.send(WriterMessage::Flush(done_tx)).is_ok() {
            let _ = done_rx.recv();
        }
    }

    fn remember(&self, object: &CasObject) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(object.clone());
        }
    }
}

impl Drop for ObjectStore {
    /// Finish pending writes before the app exits.
    fn drop(&mut self) {
        self.writer.take();
        if let Some(thread) = self.writer_thread.take() {
            let _ = thread.join();
        }
    }
}

/// A small first-in, first-out cache keyed by hash.
#[derive(Default)]
struct RecentObjects {
    objects: HashMap<Sha256Hash, CasObject>,
    order: VecDeque<Sha256Hash>,
}

impl RecentObjects {
    fn get(&self, sha256: &Sha256Hash) -> Option<CasObject> {
        self.objects.get(sha256).cloned()
    }

    fn insert(&mut self, object: CasObject) {
        let key = object.sha256.clone();
        if self.objects.insert(key.clone(), object).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > CACHE_CAPACITY {
            if let Some(oldest) = self.order.pop_front() {
                self.objects.remove(&oldest);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempWorkspace;

    #[test]
    fn commits_are_readable_at_once_and_on_disk_after_flush() {
        let workspace = TempWorkspace::new();
        let store = ObjectStore::open(workspace.path()).unwrap();
        let uuid = Uuid::now_v7();
        let first = store
            .commit(uuid, None, BlockPayload::Text { body: "one".into() })
            .unwrap();
        assert_eq!(store.read(&first).unwrap().parent_sha256, None);

        let second = store
            .commit(
                uuid,
                Some(first.clone()),
                BlockPayload::Text { body: "two".into() },
            )
            .unwrap();
        store.flush();
        let on_disk = store.cas().read(&second).unwrap();
        assert_eq!(on_disk.uuid, uuid);
        assert_eq!(on_disk.parent_sha256, Some(first));
        assert!(store.take_errors().is_empty());
    }

    #[test]
    fn committing_unchanged_content_writes_nothing() {
        let workspace = TempWorkspace::new();
        let store = ObjectStore::open(workspace.path()).unwrap();
        let payload = BlockPayload::Text {
            body: "same".into(),
        };
        let sha = store.commit(Uuid::now_v7(), None, payload.clone()).unwrap();
        store.flush();
        let again = store
            .commit(Uuid::now_v7(), Some(sha.clone()), payload)
            .unwrap();
        store.flush();
        assert_eq!(again, sha);
        assert_eq!(workspace.object_count(), 1);
    }
}
