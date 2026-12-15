//! Scripted transport failures, stalled calls and dropped responses.
use super::*;
use std::future::Future;

impl Server {
    pub fn set_offline(&self, offline: bool) {
        self.lock().offline = offline;
    }

    /// The next `times` requests to a path that contains `part` never reach the server: they are
    /// answered as a lost network would be, and nothing is done. They are logged, because the
    /// client did make them.
    pub fn drop_next(&self, part: &str, times: usize) {
        self.lock().drop_next.push((part.to_owned(), times));
    }

    /// The next `times` requests to a path that contains `part` are done, and then their answer is
    /// lost: the client is told the network failed, and only a second request finds out what
    /// happened. This is the ambiguous failure the Engine cannot rule out for a timeout.
    pub fn lose_next_answer(&self, part: &str, times: usize) {
        self.lock().lose_answer.push((part.to_owned(), times));
    }

    /// How many approvals a cancel closed. A cancel of an approval this server already closed is
    /// answered 200 and adds nothing, so this counts transitions, not requests.
    pub fn closures(&self) -> usize {
        self.lock().closures
    }

    /// Whether this request is one to lose before it is seen, taking one off the count.
    fn drop_this(&self, request: &dc::Request) -> bool {
        let mut state = self.lock();
        let (path, _) = request
            .path
            .split_once('?')
            .unwrap_or((request.path.as_str(), ""));
        if !Self::take_one(&mut state.drop_next, path) {
            return false;
        }
        // It was made, so it counts as a call.
        state.log.push(format!("{:?} {path}", request.method));
        true
    }

    /// Whether the answer to this request is lost after the server did it.
    fn lose_this_answer(&self, request: &dc::Request) -> bool {
        let mut state = self.lock();
        let (path, _) = request
            .path
            .split_once('?')
            .unwrap_or((request.path.as_str(), ""));
        Self::take_one(&mut state.lose_answer, path)
    }

    fn take_one(counts: &mut [(String, usize)], path: &str) -> bool {
        let Some((_, left)) = counts
            .iter_mut()
            .find(|(part, left)| *left > 0 && path.contains(part.as_str()))
        else {
            return false;
        };
        *left -= 1;
        true
    }

    /// Every request whose path contains `part` is answered `status` `code`, until cleared.
    pub fn refuse(&self, part: &str, status: u16, code: &str) {
        self.lock().refuse = Some((part.to_owned(), status, code.to_owned()));
    }

    /// Requests to a path that contains `part` wait, once they reach the server, until released.
    pub fn stall_on(&self, part: &str) {
        *self
            .stall
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(part.to_owned());
    }

    /// Resolves once a stalled request is waiting.
    pub async fn stalled(&self) {
        self.entered.notified().await;
    }

    pub fn release(&self) {
        *self
            .stall
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.released.notify_waiters();
    }

    pub fn clear_refusal(&self) {
        self.lock().refuse = None;
    }
}

/// The device client's transport over a shared [`Server`].
pub struct Wire(pub Arc<Server>);

impl dc::DeviceApi for Wire {
    fn send(
        &self,
        request: dc::Request,
    ) -> impl Future<Output = Result<dc::Response, dc::DeviceError>> + Send {
        // A network that loses the request before the server sees it, and one that loses the
        // answer after the server did it, are different failures with the same error.
        let dropped = self.0.drop_this(&request);
        let outcome = if dropped {
            Err(dc::DeviceError::Transport)
        } else {
            self.0.handle(&request)
        };
        let outcome = if self.0.lose_this_answer(&request) {
            Err(dc::DeviceError::Transport)
        } else {
            outcome
        };
        let server = self.0.clone();
        let stalled = server
            .stall
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|part| request.path.contains(part));
        async move {
            if stalled {
                let waiting = server.released.notified();
                tokio::pin!(waiting);
                waiting.as_mut().enable();
                server.entered.notify_one();
                waiting.await;
            }
            outcome
        }
    }
}
