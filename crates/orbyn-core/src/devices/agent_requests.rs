//! The shim-facing device requests behind the per-run token (docs/devices.md, H27).
//!
//! A request is opened only for the run its token names, only while the switch is
//! on and the CLI is ready, and only for a device in the live list. A stored grant
//! answers only when its platform and name still match that device. The Autopilot
//! lead path is the only answerer other than a person.

use std::time::Duration;

use orbyn_contracts::{
    AgentDeviceDecision, AgentDeviceState, AgentDeviceStatus, Approval, Device, DevicePlatform,
};
use serde_json::Value;

use crate::app::Core;
use crate::devices::DEVICE_NOT_FOUND_MESSAGE;
use crate::error::{CoreError, Result};
use crate::governance::approvals::{
    DeviceAsk, DeviceDecision, DeviceFacts, DeviceOpened, RunScope,
};
use crate::store::DeviceGrant;

/// How long one shim poll waits before it is told to ask again.
pub const LONG_POLL: Duration = Duration::from_secs(60);

impl Core {
    /// Opens a request for the run behind `scope`. The body names the device and
    /// agent; a warm token with no active run is refused before any row.
    pub async fn open_agent_device_request(
        &self,
        scope: &RunScope,
        ask: DeviceAsk,
    ) -> Result<DeviceOpened> {
        self.require_agent_run(scope)?;
        if let Some(reason) = self.agent_access_refusal(Some(&scope.project_id)).await? {
            return Err(access_refused(reason));
        }
        let device = self.live_device(&ask.device_id).await?;
        // The agent may name the device by id or by name; the request, the grant and
        // the audit all carry the resolved id.
        let ask = DeviceAsk {
            device_id: device.id.clone(),
            ..ask
        };
        let facts = facts_of(&device);
        let granted = match self.store.device_grant(&scope.thread_id, &device.id)? {
            Some(grant) if grant.paused => return Err(taken_over()),
            Some(grant) if grant_matches(&grant, &facts) => true,
            Some(grant) => {
                self.store.revoke_device_grant(
                    &grant.thread_id,
                    &grant.device_id,
                    "system:device_changed",
                )?;
                false
            }
            None => false,
        };
        self.gate
            .open_device_request(scope, &ask, Some(&facts), granted)
            .await
    }

    /// The state one request is in, for a token bound to the request's thread.
    pub fn agent_device_request_status(
        &self,
        id: &str,
        thread_id: &str,
    ) -> Result<AgentDeviceStatus> {
        let approval = self.store.approval(id)?;
        if approval.kind != orbyn_contracts::ActionKind::Device {
            return Err(CoreError::NotFound("approval".into()));
        }
        if approval.thread_id != thread_id {
            // Never reveal another thread's request, not even whether it exists.
            return Err(CoreError::NotFound("approval".into()));
        }
        let answer = approval
            .detail
            .get("answer")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(match approval.state {
            orbyn_contracts::ApprovalState::Pending => AgentDeviceStatus::Waiting,
            orbyn_contracts::ApprovalState::Allowed => match answer {
                "thread" => {
                    if self
                        .store
                        .device_grant(&approval.thread_id, &target(&approval))?
                        .is_some()
                    {
                        AgentDeviceStatus::Thread
                    } else {
                        // A revoked thread grant is no permission.
                        AgentDeviceStatus::Denied
                    }
                }
                "once" => AgentDeviceStatus::Once,
                _ if self
                    .store
                    .device_grant(&approval.thread_id, &target(&approval))?
                    .is_some() =>
                {
                    AgentDeviceStatus::Thread
                }
                _ => AgentDeviceStatus::Once,
            },
            _ => AgentDeviceStatus::Denied,
        })
    }

    /// Waits up to `cap` for the request to leave `waiting`, then answers its state.
    pub async fn wait_agent_device_request(
        &self,
        id: &str,
        thread_id: &str,
        cap: Duration,
    ) -> Result<AgentDeviceStatus> {
        let started = tokio::time::Instant::now();
        loop {
            let status = self.agent_device_request_status(id, thread_id)?;
            if status != AgentDeviceStatus::Waiting {
                return Ok(status);
            }
            let left = cap.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Ok(AgentDeviceStatus::Waiting);
            }
            tokio::time::sleep(left.min(Duration::from_millis(50))).await;
        }
    }

    /// As [`Self::wait_agent_device_request`], with a denial's words attached.
    /// The words go out on the first read of a denied request and are gone after.
    pub async fn poll_agent_device_request(
        &self,
        id: &str,
        thread_id: &str,
        cap: Duration,
    ) -> Result<AgentDeviceState> {
        let status = self.wait_agent_device_request(id, thread_id, cap).await?;
        let reply = if status == AgentDeviceStatus::Denied {
            self.gate.take_device_reply(id)
        } else {
            None
        };
        Ok(AgentDeviceState { status, reply })
    }

    /// Records a person's answer. The setting and the live device are checked
    /// again here, so a request opened before either changed cannot be granted.
    pub async fn decide_agent_device_request(
        &self,
        id: &str,
        decision: AgentDeviceDecision,
        reply: Option<String>,
        actor: &str,
    ) -> Result<orbyn_contracts::AgentAccessState> {
        let approval = self.store.approval(id)?;
        if approval.kind != orbyn_contracts::ActionKind::Device {
            return Err(CoreError::NotFound("approval".into()));
        }
        let thread = self.store.thread(&approval.thread_id)?;
        if let Some(reason) = self.agent_access_refusal(Some(&thread.project_id)).await? {
            return Err(access_refused(reason));
        }
        if decision != AgentDeviceDecision::Deny {
            self.require_same_device(&approval).await?;
        }
        let (decision, reply) = match decision {
            AgentDeviceDecision::Once => (DeviceDecision::Once, None),
            AgentDeviceDecision::Thread => (DeviceDecision::Thread, None),
            AgentDeviceDecision::Deny => (DeviceDecision::Deny, reply),
        };
        self.gate.decide_device(id, decision, reply, actor)?;
        self.agent_access_state(Some(&thread.project_id)).await
    }

    /// The person takes a device over from the agent that holds a grant for it, or hands it back. The grant stays;
    /// while it is paused the agent's requests for that device are refused. Not found when there is no such grant.
    pub async fn set_agent_device_paused(
        &self,
        thread_id: &str,
        device_id: &str,
        paused: bool,
        actor: &str,
    ) -> Result<orbyn_contracts::AgentAccessState> {
        if !self
            .store
            .set_device_grant_paused(thread_id, device_id, paused, actor)?
        {
            return Err(CoreError::NotFound("device grant".into()));
        }
        self.agent_access_state_for_thread(thread_id).await
    }

    /// Revokes one thread's grant for one device, a thread's whole set, one device's
    /// grants across threads, or every grant on this computer. The device itself keeps running.
    pub fn revoke_agent_device_grants(
        &self,
        thread: Option<&str>,
        device: Option<&str>,
        actor: &str,
    ) -> Result<usize> {
        match (thread, device) {
            (Some(thread), Some(device)) => Ok(usize::from(
                self.store.revoke_device_grant(thread, device, actor)?,
            )),
            (Some(thread), None) => self.store.revoke_thread_device_grants(thread, actor),
            (None, Some(device)) => self.store.revoke_grants_for_device(device, actor),
            (None, None) => self.store.revoke_all_device_grants(actor),
        }
    }

    /// Clears everything the switch granted: every grant and every waiting
    /// request. The devices themselves keep running.
    pub fn clear_agent_device_access(&self, actor: &str) -> Result<()> {
        self.store.revoke_all_device_grants(actor)?;
        self.store.expire_pending_device_requests(actor)?;
        Ok(())
    }

    /// The state after an answer or revoke, scoped to the thread's project.
    pub async fn agent_access_state_for_thread(
        &self,
        thread_id: &str,
    ) -> Result<orbyn_contracts::AgentAccessState> {
        let project = self.store.thread(thread_id)?.project_id;
        self.agent_access_state(Some(&project)).await
    }

    fn require_agent_run(&self, scope: &RunScope) -> Result<()> {
        let run = self.store.run(&scope.run_id).map_err(|_| no_active_run())?;
        if run.thread_id != scope.thread_id || run.state.is_terminal() {
            return Err(no_active_run());
        }
        Ok(())
    }

    /// The live device a request value names, by id or by name.
    async fn live_device(&self, value: &str) -> Result<Device> {
        resolve_device(self.live_devices().await?, value)
    }

    /// The live device with exactly this id. A stored approval or grant id is never
    /// matched by name: a device named like a removed device's id is another device.
    async fn live_device_exact(&self, id: &str) -> Result<Device> {
        exact_device(self.live_devices().await?, id)
    }

    async fn live_devices(&self) -> Result<Vec<Device>> {
        let list = self.devices.list().await;
        // A failed platform read is not proof that its devices are gone: only
        // grants on a platform this call could read are dropped for absent ones.
        let read: Vec<&str> = list
            .platforms
            .iter()
            .filter(|platform| platform.available)
            .map(|platform| platform_name(platform.platform))
            .collect();
        if !read.is_empty() {
            let live: Vec<String> = list
                .devices
                .iter()
                .map(|device| device.id.clone())
                .collect();
            self.store
                .revoke_absent_device_grants(&live, &read, "system:device_removed")?;
        }
        Ok(list.devices)
    }

    /// The device still has the platform and name the request was opened for.
    async fn require_same_device(&self, approval: &Approval) -> Result<Device> {
        let device = self.live_device_exact(&target(approval)).await?;
        if let Some(facts) = facts_in(&approval.detail)
            && facts != facts_of(&device)
        {
            self.store.revoke_device_grant(
                &approval.thread_id,
                &device.id,
                "system:device_changed",
            )?;
            return Err(device_changed());
        }
        Ok(device)
    }
}

/// The live device a value names: an exact Orbyn id first, else an exact match on
/// the device's name. No match is `device_not_found`; more than one is
/// `device_ambiguous`, never a guess.
fn resolve_device(mut devices: Vec<Device>, value: &str) -> Result<Device> {
    if let Some(index) = devices.iter().position(|device| device.id == value) {
        return Ok(devices.swap_remove(index));
    }
    let mut named = devices.into_iter().filter(|device| device.name == value);
    match (named.next(), named.next()) {
        (Some(device), None) => Ok(device),
        (Some(_), Some(_)) => Err(device_ambiguous()),
        _ => Err(device_not_found()),
    }
}

fn exact_device(mut devices: Vec<Device>, id: &str) -> Result<Device> {
    let index = devices
        .iter()
        .position(|device| device.id == id)
        .ok_or_else(device_not_found)?;
    Ok(devices.swap_remove(index))
}

fn device_ambiguous() -> CoreError {
    CoreError::Refused {
        status: 409,
        code: "device_ambiguous",
        message: "More than one device has that name. Use its id.".into(),
        detail: Value::Null,
    }
}

fn target(approval: &Approval) -> String {
    approval
        .detail
        .get("device")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_default()
}

fn facts_of(device: &Device) -> DeviceFacts {
    DeviceFacts {
        platform: platform_name(device.platform).to_owned(),
        name: device.name.clone(),
    }
}

fn facts_in(detail: &Value) -> Option<DeviceFacts> {
    let platform = detail.get("platform").and_then(Value::as_str)?;
    let name = detail.get("name").and_then(Value::as_str)?;
    Some(DeviceFacts {
        platform: platform.to_owned(),
        name: name.to_owned(),
    })
}

fn grant_matches(grant: &DeviceGrant, facts: &DeviceFacts) -> bool {
    grant.platform.as_deref() == Some(facts.platform.as_str())
        && grant.name.as_deref() == Some(facts.name.as_str())
}

fn platform_name(platform: DevicePlatform) -> &'static str {
    match platform {
        DevicePlatform::Android => "android",
        DevicePlatform::Ios => "ios",
    }
}

/// The agent's request while the person has the device: fixed words, never the person's activity.
fn taken_over() -> CoreError {
    CoreError::Refused {
        status: 409,
        code: "device_taken_over",
        message: "The person is using this device. Wait for them to hand it back.".to_owned(),
        detail: Value::Null,
    }
}

fn access_refused(reason: &str) -> CoreError {
    CoreError::Refused {
        status: 403,
        code: "agent_access_off",
        message: reason.to_owned(),
        detail: Value::Null,
    }
}

fn no_active_run() -> CoreError {
    CoreError::Refused {
        status: 409,
        code: "no_active_run",
        message: "This agent has no run to ask from.".into(),
        detail: Value::Null,
    }
}

fn device_not_found() -> CoreError {
    CoreError::Refused {
        status: 404,
        code: "device_not_found",
        message: DEVICE_NOT_FOUND_MESSAGE.to_owned(),
        detail: Value::Null,
    }
}

fn device_changed() -> CoreError {
    CoreError::Refused {
        status: 409,
        code: "device_changed",
        message: "That device is no longer the one this request named.".into(),
        detail: Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_contracts::PermissionMode;

    use super::*;
    use crate::app::CoreConfig;
    use crate::devices::test_support::Fake;
    use crate::governance::approvals::RunScope;
    use crate::store::{Admission, DeviceGrantFacts, NewProject, NewThread};
    use crate::testing::TempDir;

    struct Fixture {
        core: crate::app::Core,
        scope: RunScope,
        fake: Fake,
        _dir: TempDir,
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new();
        let fake = Fake::new();
        let data = dir.path().join("data");
        let devices = crate::devices::Devices::for_tests(
            fake.all_tools(),
            crate::devices::Timeouts::default(),
            None,
            data.clone(),
            None,
        );
        let mut config = CoreConfig::new(data, "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.known_engine_ids = Some(Vec::new());
        let mut core = crate::app::Core::open(config).unwrap();
        core.devices = Arc::new(devices);
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: &work.to_string_lossy(),
                name: "p",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "t").unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "t".into(),
                engine: "claude".into(),
                model: None,
                cwd: work.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let run = core
            .store
            .admit_run(Admission {
                thread_id: &thread.id,
                prompt: "p",
                actor: "t",
            })
            .unwrap();
        core.store.mark_starting(&run.id).unwrap();
        core.store.mark_running(&run.id).unwrap();
        Fixture {
            scope: RunScope {
                run_id: run.id,
                thread_id: thread.id,
                project_id: thread.project_id,
                engine: "claude".into(),
                family: "claude".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
            core,
            fake,
            _dir: dir,
        }
    }

    #[tokio::test]
    async fn a_warm_token_without_a_run_is_refused_before_anything_is_opened() {
        let f = fixture();
        let scope = RunScope {
            run_id: "warm-1".into(),
            ..f.scope.clone()
        };
        let error = f
            .core
            .open_agent_device_request(
                &scope,
                DeviceAsk {
                    device_id: "android:Pixel_8".into(),
                    agent: "claude".into(),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "no_active_run");
        assert!(
            f.core
                .store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .is_empty()
        );
        assert_eq!(f.fake.calls().len(), 0, "no device tool ran");
    }

    #[tokio::test]
    async fn a_stored_grant_does_not_answer_while_the_switch_is_off() {
        let f = fixture();
        f.core
            .store
            .insert_device_grant_with(
                &f.scope.thread_id,
                "android:Pixel_8",
                "claude",
                &DeviceGrantFacts {
                    platform: Some("android".into()),
                    name: Some("Pixel_8".into()),
                    ..DeviceGrantFacts::default()
                },
            )
            .unwrap();
        let error = f
            .core
            .open_agent_device_request(
                &f.scope,
                DeviceAsk {
                    device_id: "android:Pixel_8".into(),
                    agent: "claude".into(),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "agent_access_off");
        assert!(
            f.core
                .store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn the_live_list_decides_a_device_and_drops_grants_for_absent_ones() {
        let f = fixture();
        f.core
            .store
            .insert_device_grant(&f.scope.thread_id, "android:Gone", "claude")
            .unwrap();
        f.core
            .store
            .insert_device_grant(&f.scope.thread_id, "android:Pixel_8", "claude")
            .unwrap();
        let device = f.core.live_device("android:Pixel_8").await.unwrap();
        assert_eq!(device.name, "Pixel_8");
        assert!(
            f.core
                .store
                .device_grant(&f.scope.thread_id, "android:Gone")
                .unwrap()
                .is_none(),
            "a removed device's grant was kept"
        );
        assert!(
            f.core
                .store
                .device_grant(&f.scope.thread_id, "android:Pixel_8")
                .unwrap()
                .is_some()
        );
        let error = f.core.live_device("android:Gone").await.unwrap_err();
        assert_eq!(error.code(), "device_not_found");
    }

    #[tokio::test]
    async fn a_denials_words_reach_the_agent_on_the_first_poll_only() {
        let f = fixture();
        let device = DeviceAsk {
            device_id: "android:Pixel_8".into(),
            agent: "claude".into(),
        };
        let facts = DeviceFacts {
            platform: "android".into(),
            name: "Pixel_8".into(),
        };
        let opened = f
            .core
            .gate
            .open_device_request(&f.scope, &device, Some(&facts), false)
            .await
            .unwrap();
        f.core
            .gate
            .decide_device(
                &opened.id,
                DeviceDecision::Deny,
                Some("Use the emulator, not my phone.".into()),
                "user",
            )
            .unwrap();
        let wait = Duration::from_millis(50);
        let first = f
            .core
            .poll_agent_device_request(&opened.id, &f.scope.thread_id, wait)
            .await
            .unwrap();
        assert_eq!(first.status, AgentDeviceStatus::Denied);
        assert_eq!(
            first.reply.as_deref(),
            Some("Use the emulator, not my phone.")
        );
        let second = f
            .core
            .poll_agent_device_request(&opened.id, &f.scope.thread_id, wait)
            .await
            .unwrap();
        assert_eq!(second.status, AgentDeviceStatus::Denied);
        assert_eq!(second.reply, None);
        let other = f
            .core
            .poll_agent_device_request(&opened.id, "other-thread", wait)
            .await
            .unwrap_err();
        assert_eq!(other.code(), "not_found");
    }

    #[tokio::test]
    async fn a_failed_platform_read_keeps_its_grants_while_another_platform_is_judged() {
        let f = fixture();
        f.fake.set("android_mode", "fail");
        for device in ["android:Pixel_8", "ios:Gone", "ios:UDID-1"] {
            let platform = device.split_once(':').map(|(head, _)| head.to_owned());
            f.core
                .store
                .insert_device_grant_with(
                    &f.scope.thread_id,
                    device,
                    "claude",
                    &DeviceGrantFacts {
                        platform,
                        ..DeviceGrantFacts::default()
                    },
                )
                .unwrap();
        }
        let device = f.core.live_device("ios:UDID-1").await.unwrap();
        assert_eq!(device.platform, DevicePlatform::Ios);
        let held = |id: &str| {
            f.core
                .store
                .device_grant(&f.scope.thread_id, id)
                .unwrap()
                .is_some()
        };
        assert!(
            held("android:Pixel_8"),
            "an unreadable platform lost a grant"
        );
        assert!(
            !held("ios:Gone"),
            "an absent device on a read platform kept its grant"
        );
        assert!(held("ios:UDID-1"));
    }

    #[tokio::test]
    async fn the_status_follows_once_thread_and_deny() {
        let f = fixture();
        let device = DeviceAsk {
            device_id: "android:Pixel_8".into(),
            agent: "claude".into(),
        };
        let facts = DeviceFacts {
            platform: "android".into(),
            name: "Pixel_8".into(),
        };
        let once = f
            .core
            .gate
            .open_device_request(&f.scope, &device, Some(&facts), false)
            .await
            .unwrap();
        assert_eq!(once.status, AgentDeviceStatus::Waiting);
        assert_eq!(
            f.core
                .agent_device_request_status(&once.id, &f.scope.thread_id)
                .unwrap(),
            AgentDeviceStatus::Waiting
        );
        f.core
            .gate
            .decide_device(&once.id, DeviceDecision::Once, None, "user")
            .unwrap();
        assert_eq!(
            f.core
                .agent_device_request_status(&once.id, &f.scope.thread_id)
                .unwrap(),
            AgentDeviceStatus::Once
        );
        let thread = f
            .core
            .gate
            .open_device_request(&f.scope, &device, Some(&facts), false)
            .await
            .unwrap();
        f.core
            .gate
            .decide_device(&thread.id, DeviceDecision::Thread, None, "user")
            .unwrap();
        assert_eq!(
            f.core
                .agent_device_request_status(&thread.id, &f.scope.thread_id)
                .unwrap(),
            AgentDeviceStatus::Thread
        );
        assert!(
            f.core
                .store
                .device_grant(&f.scope.thread_id, "android:Pixel_8")
                .unwrap()
                .is_some()
        );
        assert_eq!(
            f.core
                .agent_device_request_status(&thread.id, "other-thread")
                .unwrap_err()
                .code(),
            "not_found"
        );
    }

    fn live(id: &str, name: &str, platform: DevicePlatform) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
            platform,
            state: orbyn_contracts::DeviceState::Booted,
            version: String::new(),
            foldable: false,
            fold: None,
            orientation: None,
            unresponsive_secs: None,
            exit_code: None,
            ended_secs_ago: None,
        }
    }

    #[test]
    fn a_device_value_is_an_exact_id_first() {
        let devices = vec![
            live("android:Pixel_8", "Pixel_8", DevicePlatform::Android),
            // A device whose NAME equals another's id never shadows the id.
            live("ios:UDID-1", "android:Pixel_8", DevicePlatform::Ios),
        ];
        assert_eq!(
            resolve_device(devices, "android:Pixel_8").unwrap().id,
            "android:Pixel_8"
        );
    }

    #[test]
    fn revalidating_an_approval_never_falls_back_to_a_name() {
        // Device A is gone and device B is named like A's id.
        let devices = vec![live("android:B", "android:A", DevicePlatform::Android)];
        assert_eq!(
            exact_device(devices.clone(), "android:A")
                .unwrap_err()
                .code(),
            "device_not_found"
        );
        // A request still resolves that name to B.
        assert_eq!(
            resolve_device(devices, "android:A").unwrap().id,
            "android:B"
        );
    }

    #[test]
    fn a_unique_device_name_resolves_to_its_id() {
        let devices = vec![
            live("android:Pixel_8", "Pixel_8", DevicePlatform::Android),
            live("ios:UDID-1", "iPhone 15", DevicePlatform::Ios),
        ];
        assert_eq!(
            resolve_device(devices, "iPhone 15").unwrap().id,
            "ios:UDID-1"
        );
    }

    #[test]
    fn an_ambiguous_or_unknown_name_is_refused_never_guessed() {
        let devices = vec![
            live("ios:UDID-1", "iPhone 15", DevicePlatform::Ios),
            live("ios:UDID-2", "iPhone 15", DevicePlatform::Ios),
        ];
        assert_eq!(
            resolve_device(devices.clone(), "iPhone 15")
                .unwrap_err()
                .code(),
            "device_ambiguous"
        );
        assert_eq!(
            resolve_device(devices, "iPhone 16").unwrap_err().code(),
            "device_not_found"
        );
        // Matching is exact: no case folding, no prefix.
        assert!(resolve_device(Vec::new(), "iphone 15").is_err());
    }

    fn grant(platform: Option<&str>, name: Option<&str>) -> DeviceGrant {
        DeviceGrant {
            thread_id: "thread".into(),
            device_id: "android:Pixel_8".into(),
            agent: "alpha".into(),
            platform: platform.map(str::to_owned),
            name: name.map(str::to_owned),
            by: None,
            mode: None,
            granted_at: String::new(),
            paused: false,
        }
    }

    #[test]
    fn a_grant_matches_only_the_same_platform_and_name() {
        let facts = DeviceFacts {
            platform: "android".into(),
            name: "Pixel_8".into(),
        };
        assert!(grant_matches(
            &grant(Some("android"), Some("Pixel_8")),
            &facts
        ));
        assert!(!grant_matches(&grant(Some("ios"), Some("Pixel_8")), &facts));
        assert!(!grant_matches(
            &grant(Some("android"), Some("Pixel_9")),
            &facts
        ));
        assert!(
            !grant_matches(&grant(None, None), &facts),
            "a grant stored before the facts were kept never matches"
        );
    }

    #[tokio::test]
    async fn agent_access_state_lists_pending_requests_oldest_first_and_keeps_request_newest() {
        let f = fixture();
        let first = f
            .core
            .gate
            .open_device_request(
                &f.scope,
                &DeviceAsk {
                    device_id: "android:Pixel_8".into(),
                    agent: "Claude Code".into(),
                },
                Some(&DeviceFacts {
                    platform: "android".into(),
                    name: "Pixel_8".into(),
                }),
                false,
            )
            .await
            .unwrap();
        let second = f
            .core
            .gate
            .open_device_request(
                &f.scope,
                &DeviceAsk {
                    device_id: "ios:UDID-1".into(),
                    agent: "Claude Code".into(),
                },
                Some(&DeviceFacts {
                    platform: "ios".into(),
                    name: "iPad Pro".into(),
                }),
                false,
            )
            .await
            .unwrap();

        let state = f
            .core
            .agent_access_state(Some(&f.scope.project_id))
            .await
            .unwrap();
        let ids: Vec<&str> = state.requests.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec![first.id.as_str(), second.id.as_str()]);
        assert_eq!(
            state.request.as_ref().map(|r| r.id.as_str()),
            Some(second.id.as_str())
        );

        f.core
            .gate
            .decide_device(&first.id, DeviceDecision::Deny, None, "user")
            .unwrap();
        let after_first = f
            .core
            .agent_access_state(Some(&f.scope.project_id))
            .await
            .unwrap();
        let ids: Vec<&str> = after_first.requests.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec![second.id.as_str()]);
        assert_eq!(
            after_first.request.as_ref().map(|r| r.id.as_str()),
            Some(second.id.as_str())
        );

        f.core
            .gate
            .decide_device(&second.id, DeviceDecision::Once, None, "user")
            .unwrap();
        let after_second = f
            .core
            .agent_access_state(Some(&f.scope.project_id))
            .await
            .unwrap();
        assert!(after_second.requests.is_empty());
        assert!(after_second.request.is_none());
    }
}
