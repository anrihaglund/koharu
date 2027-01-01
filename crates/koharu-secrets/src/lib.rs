//! Each call asks the OS credential store, which can block, waiting for the
//! user to unlock it, so it runs on a blocking thread, never on the async worker
//! that awaits it.

use keyring_core::Entry;
use secrecy::{SecretBox, zeroize::Zeroize};
use serde::{Deserialize, Serialize, Serializer};
use tokio::sync::Mutex;

pub use secrecy::{ExposeSecret, SerializableSecret};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(transparent)]
pub struct SecretString(SecretBox<SecretValue>);

impl Default for SecretString {
    fn default() -> Self {
        Self::from(String::new())
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self(SecretBox::new(Box::new(SecretValue(value))))
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::from(value.to_owned())
    }
}

impl ExposeSecret<str> for SecretString {
    fn expose_secret(&self) -> &str {
        &self.0.expose_secret().0
    }
}

#[derive(Clone, Deserialize)]
#[serde(transparent)]
struct SecretValue(String);

impl Zeroize for SecretValue {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl secrecy::CloneableSecret for SecretValue {}

impl Serialize for SecretValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str("[REDACTED]")
    }
}

impl SerializableSecret for SecretValue {}

const SERVICE: &str = "koharufork";

/// Load a Koharu secret by key, returning `None` when no credential exists.
pub async fn get(key: &str) -> anyhow::Result<Option<SecretString>> {
    let key = key.to_owned();
    blocking(move || match entry(&key)?.get_password() {
        Ok(value) => Ok(Some(SecretString::from(value))),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(error) => Err(error.into()),
    })
    .await
}

/// Store a Koharu secret by key.
pub async fn set(key: &str, secret: SecretString) -> anyhow::Result<()> {
    let key = key.to_owned();
    blocking(move || {
        entry(&key)?.set_password(secret.expose_secret())?;
        Ok(())
    })
    .await
}

/// Delete a Koharu secret by key. Missing credentials are treated as success.
pub async fn delete(key: &str) -> anyhow::Result<()> {
    let key = key.to_owned();
    blocking(move || match entry(&key)?.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(error) => Err(error.into()),
    })
    .await
}

/// The calls' turns, in the order they're made.
static TURN: Mutex<()> = Mutex::const_new(());

/// `call` on a blocking thread, in its turn, which it keeps until it ends, even
/// once its caller stops waiting: a stopped save still lands before the next
/// call reads.
async fn blocking<T: Send + 'static>(
    call: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let turn = TURN.lock().await;
    tokio::task::spawn_blocking(move || {
        let _turn = turn;
        call()
    })
    .await?
}

fn entry(key: &str) -> anyhow::Result<Entry> {
    Ok(keyring::Entry::new(SERVICE, key)?.inner)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn calls_run_one_at_a_time_in_the_order_they_are_made() {
        let running = Arc::new(AtomicUsize::new(0));
        let overlapped = Arc::new(AtomicUsize::new(0));
        let order = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut calls = Vec::new();
        for index in 0..4 {
            let (running, overlapped, order) = (running.clone(), overlapped.clone(), order.clone());
            calls.push(tokio::spawn(blocking(move || {
                if running.fetch_add(1, Ordering::SeqCst) != 0 {
                    overlapped.fetch_add(1, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(20));
                order.lock().unwrap().push(index);
                running.fetch_sub(1, Ordering::SeqCst);
                Ok(index)
            })));
            // Each call takes its turn before the next is made.
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        for call in calls {
            call.await.unwrap().unwrap();
        }
        assert_eq!(overlapped.load(Ordering::SeqCst), 0);
        assert_eq!(*order.lock().unwrap(), [0, 1, 2, 3]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_whose_caller_stopped_waiting_still_finishes_before_the_next() {
        let done = Arc::new(AtomicUsize::new(0));
        let flag = done.clone();
        let (started, has_started) = tokio::sync::oneshot::channel();
        // The caller stops waiting only once its call has started: the tests
        // share `TURN`, so a timeout can end while the call still awaits its turn.
        tokio::select! {
            biased;
            result = has_started => result.unwrap(),
            _ = blocking(move || {
                started.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(80));
                flag.store(1, Ordering::SeqCst);
                Ok(())
            }) => unreachable!("the call reports its start before it ends"),
        }
        let seen = blocking({
            let done = done.clone();
            move || Ok(done.load(Ordering::SeqCst))
        })
        .await
        .unwrap();
        assert_eq!(seen, 1);
    }
}
