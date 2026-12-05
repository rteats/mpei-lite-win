//! Shared queue for the BARS actor and the Settings export. A completed
//! network/parse step only enqueues typed data; it never touches the disk.
use mpei_core::{
    Storage,
    bars::{DiagnosticEvent, Trace},
};
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex},
};

const MAX_PENDING: usize = 256;

pub(crate) struct BarsJournal {
    storage: Arc<Storage>,
    serial: Arc<Mutex<()>>,
    pending: Mutex<VecDeque<DiagnosticEvent>>,
}

impl BarsJournal {
    pub fn new(storage: Arc<Storage>, serial: Arc<Mutex<()>>) -> Self {
        Self {
            storage,
            serial,
            pending: Mutex::new(VecDeque::new()),
        }
    }

    pub fn observer(self: &Arc<Self>) -> Trace {
        let journal = self.clone();
        Trace::new(move |event| {
            let mut queue = journal.pending.lock().unwrap_or_else(|e| e.into_inner());
            if queue.len() == MAX_PENDING {
                queue.pop_front();
            }
            queue.push_back(event);
        })
    }

    // The Settings exporter already holds the journal's shared disk lock.
    pub fn write_pending(&self) -> io::Result<()> {
        let mut batch = {
            let mut queue = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *queue)
        };
        while let Some(&event) = batch.front() {
            if let Err(error) = self.storage.record_bars(event) {
                let mut queue = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                batch.append(&mut queue);
                if batch.len() > MAX_PENDING {
                    batch.drain(..batch.len() - MAX_PENDING);
                }
                *queue = batch;
                return Err(error);
            }
            batch.pop_front();
        }
        Ok(())
    }

    pub async fn flush(self: &Arc<Self>) {
        let journal = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _guard = journal.serial.lock().unwrap_or_else(|e| e.into_inner());
            journal.write_pending()
        })
        .await;
    }
}
