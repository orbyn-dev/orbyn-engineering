//! The processes one worker's turn started, so its end can end them (#436, box 4).
//!
//! A worker's engine process leads its own process group on Unix and sits in its own job object on Windows
//! (`host::process`), so every process its shell starts inherits that group and job. A background process a worker
//! leaves running would otherwise outlive the turn: it can edit a protected file after a check has read it, or be read
//! out of `ps` while a check runs. [`kill_left_behind`] ends that whole tree when the turn ends, before the checks run;
//! the owner still kills it on drop, which is what a run whose tree this never recorded relies on.
//!
//! Only a Crew worker's run is recorded. A person's own thread keeps its background processes, as a terminal tab does,
//! and so does a run whose engine is a shared engine host rather than a process of its own.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use crate::host::process::ProcessTree;

/// `(thread, tree)` for each worker turn whose engine process its owner still holds. The entry is `Weak`, so a turn
/// whose process is already gone — its owner dropped, and that drop killed the tree — has nothing left to kill, and an
/// entry can never signal a pid the machine has since given to another process.
type Live = Vec<(String, Weak<ProcessTree>)>;

fn live() -> &'static Mutex<Live> {
    static LIVE: OnceLock<Mutex<Live>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(Vec::new()))
}

fn lock() -> MutexGuard<'static, Live> {
    live()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Records the tree `thread`'s worker turn runs in. A run of a person's own thread (`worker` false) is not recorded: its
/// background processes are its own, as a terminal tab's are.
pub(crate) fn track(thread: &str, worker: bool, tree: Arc<ProcessTree>) {
    if !worker {
        return;
    }
    let mut live = lock();
    // One entry per thread: this turn's tree replaced an earlier one, and a tree whose owner is gone is dropped here
    // rather than kept until the thread's next turn.
    live.retain(|(at, tree)| at != thread && tree.strong_count() > 0);
    live.push((thread.to_owned(), Arc::downgrade(&tree)));
}

/// Ends everything the turn of `thread` started, and forgets it: the turn is over, so nothing it left running may
/// outlive it. Called before the checks run, so a process the worker left behind cannot edit a protected file after a
/// check has read it, nor be read out of `ps` while a check runs.
pub(crate) fn kill_left_behind(thread: &str) {
    let ended: Vec<Weak<ProcessTree>> = {
        let mut live = lock();
        let (ours, rest) = std::mem::take(&mut *live)
            .into_iter()
            .partition(|(at, _)| at == thread);
        *live = rest;
        ours.into_iter().map(|(_, tree)| tree).collect()
    };
    for tree in ended {
        // A tree whose owner already dropped is dead already: that drop killed it, and the pid is no longer certainly
        // its own. The group (Unix) or job object (Windows) is what ends the processes the turn started while the
        // engine process is still held.
        if let Some(tree) = tree.upgrade() {
            tree.kill();
        }
    }
}
