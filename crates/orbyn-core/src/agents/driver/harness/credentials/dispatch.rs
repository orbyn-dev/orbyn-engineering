//! Resolve once off the executor, then allow one read for the same request.
use std::sync::{Arc, Mutex};

use orbyn_harness::AdmittedProviderPlan;

use super::{CredentialError, HarnessCredentialResolver, RedactedSecret};

struct DispatchCredential {
    plan: AdmittedProviderPlan,
    secret: Mutex<Option<Option<RedactedSecret>>>,
}

impl HarnessCredentialResolver for DispatchCredential {
    fn resolve(
        &self,
        plan: &AdmittedProviderPlan,
    ) -> Result<Option<RedactedSecret>, CredentialError> {
        if plan != &self.plan {
            return Err(CredentialError::BindingMismatch);
        }
        self.secret
            .lock()
            .ok()
            .and_then(|mut value| value.take())
            .ok_or(CredentialError::Missing)
    }
}

/// Prepare a single transport dispatch without blocking its async deadline.
/// Never cache the returned resolver. Dropping this future cannot cancel a pending
/// keychain read, but its worker has neither a message nor a way to dispatch one.
pub async fn resolve_for_dispatch(
    resolver: Arc<dyn HarnessCredentialResolver>,
    plan: &AdmittedProviderPlan,
) -> Result<Arc<dyn HarnessCredentialResolver>, CredentialError> {
    let plan = plan.clone();
    let pinned = tokio::task::spawn_blocking(move || {
        resolver.resolve(&plan).map(|secret| DispatchCredential {
            plan,
            secret: Mutex::new(Some(secret)),
        })
    })
    .await
    .map_err(|_| CredentialError::StoreUnavailable("credential worker stopped".into()))??;
    Ok(Arc::new(pinned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_harness::{AuthMode, ProviderProtocol};
    use std::sync::mpsc;
    use tokio::sync::oneshot;
    use tokio::time::{Duration, advance, timeout};

    fn plan() -> AdmittedProviderPlan {
        AdmittedProviderPlan {
            profile_id: "test".into(),
            revision: 2,
            protocol: ProviderProtocol::OpenAiChatCompletions,
            normalized_route: "https://example.test/v1/chat/completions".into(),
            auth_mode: AuthMode::BearerKey,
            credential_ref: Some("test/KEY".into()),
            requested_model: "small".into(),
            capabilities: Default::default(),
            capability_version: 1,
            tools_permitted: false,
            extra_headers: Default::default(),
        }
    }

    #[tokio::test]
    async fn dispatch_is_bound_and_single_use() {
        let source = super::super::MemoryHarnessCredentialResolver::new();
        let mut p = plan();
        source.put_bound("test/KEY", &p.normalized_route, p.revision, "fixture");
        let pinned = resolve_for_dispatch(Arc::new(source), &p).await.unwrap();
        p.revision += 1;
        assert!(matches!(
            pinned.resolve(&p),
            Err(CredentialError::BindingMismatch)
        ));
        p.revision -= 1;
        assert!(pinned.resolve(&p).unwrap().is_some());
        assert!(matches!(pinned.resolve(&p), Err(CredentialError::Missing)));
    }

    struct SlowResolver {
        started: tokio::sync::Notify,
        release: Mutex<mpsc::Receiver<()>>,
        finished: tokio::sync::Notify,
    }

    impl HarnessCredentialResolver for SlowResolver {
        fn resolve(
            &self,
            _: &AdmittedProviderPlan,
        ) -> Result<Option<RedactedSecret>, CredentialError> {
            self.started.notify_one();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            self.finished.notify_one();
            Ok(Some(RedactedSecret::new("fixture")))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn expired_keychain_read_cannot_dispatch_late() {
        let (release, rx) = mpsc::channel();
        let slow = Arc::new(SlowResolver {
            started: Default::default(),
            release: Mutex::new(rx),
            finished: Default::default(),
        });
        let resolver = slow.clone();
        let (sent, delivered) = oneshot::channel();
        let call = tokio::spawn(async move {
            timeout(Duration::from_secs(3), async move {
                let pinned = resolve_for_dispatch(resolver, &plan()).await.unwrap();
                sent.send(pinned.resolve(&plan()).unwrap().is_some())
                    .unwrap();
            })
            .await
        });
        slow.started.notified().await;
        advance(Duration::from_secs(4)).await;
        let result = call.await.unwrap();
        release.send(()).unwrap();
        slow.finished.notified().await;
        assert!(result.is_err());
        assert!(delivered.await.is_err());
    }
}
